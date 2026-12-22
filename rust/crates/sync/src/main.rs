//! Rust-порт демона yandex-rclone-sync.
//!
//! Совместим с Python-версией по файлам состояния (config.json, status.json,
//! flags/, skip.json) и по вызову rclone bisync. Сам rclone не трогаем.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use clap::Parser;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use yandex_rclone_core::config::Config;
use yandex_rclone_core::log::log;
use yandex_rclone_core::now_iso;
use yandex_rclone_core::paths;
use yandex_rclone_core::platform;
use yandex_rclone_core::skip;
use yandex_rclone_core::status::Status;

mod watch;
use watch::{FolderWatcher, WatchSignature};

/// Свежесть кэша каталогов облака (cloud-folders.json), см. cached_remote_dirs.
const CLOUD_CACHE_TTL_SECS: u64 = 3600;

/// Минимум свободного места: локально — 1 ГиБ, в облаке — 200 МиБ.
const MIN_LOCAL_FREE: u64 = 1024 * 1024 * 1024;
const MIN_CLOUD_FREE: u64 = 200 * 1024 * 1024;

/// Жёсткий предел числа удалений для зеркалирования пустой папки. Даже если
/// пользователь отключил maxDelete для обычного bisync (0), destructive-проход
/// не должен быть безлимитным.
const EMPTY_MIRROR_MAX_DELETE: i64 = 100;

#[derive(Parser, Debug)]
#[command(
    name = "yandex-rclone-sync",
    version,
    about = "Демон двусторонней синхронизации Яндекс.Диска через rclone bisync"
)]
struct Args {
    /// Один проход и выход
    #[arg(long)]
    once: bool,
    /// Пробный проход без изменений
    #[arg(long)]
    dry_run: bool,
}

fn main() {
    let args = Args::parse();
    if let Err(err) = run(args) {
        eprintln!("{err:#}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<()> {
    for dir in [
        paths::state_dir(),
        paths::log_path().parent().unwrap().to_path_buf(),
        paths::flags_dir(),
        paths::bisync_dir(),
        paths::first_run_dir(),
    ] {
        fs::create_dir_all(&dir)?;
    }

    let mut lock = platform::FileLock::new();
    if !lock.acquire(&paths::lock_path())? {
        eprintln!("уже запущен другой экземпляр синхронизации");
        std::process::exit(1);
    }

    let stop = Arc::new(AtomicBool::new(false));
    install_signals(&stop);
    clean_stale_locks();

    let mut status = Status::load(&paths::status_path());
    let cfg0 = Config::load(&paths::config_path());
    status.set("paused", json!(paths::flags_dir().join("pause").exists()));
    status.set("interval", json!(cfg0.interval_seconds));
    status.set("running", json!(true));
    status.set("pid", json!(std::process::id()));
    status.save()?;
    log(&paths::log_path(), "=== демон запущен (rust) ===");
    // Флаги от предыдущего запуска (например, `now` от set-config перед
    // перезапуском службы) не должны вызывать лишний полный цикл после
    // первого обхода при старте.
    let _ = fs::remove_file(paths::flags_dir().join("now"));
    let _ = fs::remove_file(paths::flags_dir().join("watch-dirty"));

    let mut last_quota = Instant::now() - Duration::from_secs(3600);
    let mut folder_watcher: Option<FolderWatcher> = None;
    let mut pending_dirty: HashSet<String> = HashSet::new();
    let mut history: HashMap<String, FolderHistory> = HashMap::new();
    let mut hash_warned = false;
    let mut last_full: Option<Instant> = None;
    let mut last_cycle_end: Instant;
    let mut wake = Wake::Full;
    let mut next_update_check = Instant::now() + Duration::from_secs(5);
    while !stop.load(Ordering::Relaxed) {
        let cfg = Config::load(&paths::config_path());
        status.set("interval", json!(cfg.interval_seconds));
        status.retain_folders(&cfg.folders);

        if paths::flags_dir().join("pause").exists() {
            status.set("paused", json!(true));
            status.set("state", json!("paused"));
            status.save()?;
            sleep_cancellable(Duration::from_secs(2), &stop);
            wake = Wake::Full;
            continue;
        }
        status.set("paused", json!(false));
        update_watcher(&mut folder_watcher, &cfg, &stop);

        // hash перечитывает все файлы для md5 на каждом цикле — на HDD это
        // главный источник нагрузки; предупреждаем один раз на конфигурацию.
        if cfg.track_renames && cfg.track_renames_strategy == "hash" {
            if !hash_warned {
                log(
                    &paths::log_path(),
                    "WARN: trackRenamesStrategy=hash — rclone перечитывает все файлы для md5 на каждом цикле (на HDD это сильно нагружает диск); рекомендуется modtime",
                );
                hash_warned = true;
            }
        } else {
            hash_warned = false;
        }

        // Ежедневная фоновая проверка обновлений (без автoустановки):
        // control сам проверит, прошли ли сутки с прошлого запроса.
        if cfg.update_auto_check && Instant::now() >= next_update_check {
            next_update_check = Instant::now() + Duration::from_secs(6 * 3600);
            let control = platform::app_path("yandex-rclone-control");
            platform::spawn_detached(&control, &["check-update", "--if-due", "--auto"]);
        }

        let check_quota = last_quota.elapsed() >= Duration::from_secs(900);
        if check_quota {
            // Квота — отдельным вызовом rclone about, не чаще раза в 15 минут.
            last_quota = Instant::now();
        }

        let only: Option<Vec<String>> = match &wake {
            Wake::Full => None,
            Wake::Partial(list) => Some(list.clone()),
            Wake::Stop => break,
        };
        let is_full = only.is_none();
        if is_full {
            // Полный цикл покрывает все папки: старые записи наблюдателя
            // (накопленные до него) не должны запустить лишний частичный цикл.
            pending_dirty.clear();
            let _ = fs::remove_file(paths::flags_dir().join("watch-dirty"));
        }
        if let Some(list) = &only {
            log(
                &paths::log_path(),
                &format!(
                    "WATCH: синхронизация изменившихся папок: {}",
                    list.join(", ")
                ),
            );
        }

        // Небольшая пауза после цикла даёт событиям файловой системы «осесть»;
        // наблюдатель больше не подавляется, поэтому правки в синхронизируемой
        // папке тоже попадают в watch-dirty.
        let cycle_result = cycle(
            &cfg,
            &mut status,
            &stop,
            args.dry_run,
            only.as_deref(),
            &mut history,
            check_quota,
        );
        sleep_cancellable(Duration::from_millis(500), &stop);
        cycle_result?;
        last_cycle_end = Instant::now();
        if is_full {
            last_full = Some(last_cycle_end);
        }
        if args.once {
            break;
        }
        wake = wait_for_work(
            &cfg,
            &status,
            &mut pending_dirty,
            &history,
            last_full,
            last_cycle_end,
            &stop,
        );
    }

    status.set("running", json!(false));
    if paths::flags_dir().join("pause").exists() {
        status.set("state", json!("paused"));
    }
    status.save()?;
    log(&paths::log_path(), "=== демон остановлен ===");
    lock.release();
    Ok(())
}

fn install_signals(stop: &Arc<AtomicBool>) {
    let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, stop.clone());
    #[cfg(unix)]
    {
        let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone());
    }
}

fn sleep_cancellable(duration: Duration, stop: &Arc<AtomicBool>) {
    let end = Instant::now() + duration;
    while Instant::now() < end && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Создаёт/пересоздаёт наблюдатель при смене watch/watchDebounceMs/папок/
/// исключений в конфиге; при `watch: false` выключает его.
fn update_watcher(slot: &mut Option<FolderWatcher>, cfg: &Config, stop: &Arc<AtomicBool>) {
    if !cfg.watch {
        if slot.take().is_some() {
            log(&paths::log_path(), "WATCH: наблюдение выключено");
        }
        return;
    }
    let signature = WatchSignature {
        debounce_ms: cfg.watch_debounce_ms.max(200) as u64,
        folders: cfg
            .folder_pairs()
            .into_iter()
            .map(|(folder, _, local)| (folder, local))
            .collect(),
        excludes: cfg.excludes.clone(),
    };
    let need_new = match slot {
        Some(watcher) => watcher.signature != signature,
        None => true,
    };
    if need_new {
        match FolderWatcher::start(signature, stop.clone()) {
            Ok(watcher) => {
                log(
                    &paths::log_path(),
                    &format!(
                        "WATCH: наблюдение включено (папок: {}, под наблюдением каталогов: {}, задержка {} мс)",
                        watcher.signature.folders.len(),
                        watcher.watched_count(),
                        watcher.signature.debounce_ms
                    ),
                );
                *slot = Some(watcher);
            }
            Err(err) => {
                *slot = None;
                log(&paths::log_path(), &format!("WATCH: {err}"));
            }
        }
    } else if let Some(watcher) = slot.as_mut() {
        watcher.add_folders();
    }
}

/// История последнего цикла папки — для адаптивной паузы перед следующим
/// watcher-циклом (чтобы тяжёлые папки не синхронизировались сплошным потоком).
#[derive(Clone, Copy)]
struct FolderHistory {
    last_end: Instant,
    last_duration: Duration,
}

enum Wake {
    /// Полный цикл по всем папкам (интервал, `flags/now`).
    Full,
    /// Синхронизировать только изменившиеся папки (список имён из config.json).
    Partial(Vec<String>),
    Stop,
}

/// Читает и удаляет накопленный наблюдателем список изменившихся папок
/// (`flags/watch-dirty`, по одной JSON-строке на папку).
fn take_watch_dirty() -> Vec<String> {
    let path = paths::flags_dir().join("watch-dirty");
    if !path.exists() {
        return Vec::new();
    }
    // Переименовываем перед чтением: наблюдатель, дописывающий файл,
    // не потеряет свои строки из-за удаления между read и remove.
    let tmp = paths::flags_dir().join(format!("watch-dirty.take-{}", std::process::id()));
    if fs::rename(&path, &tmp).is_err() {
        return Vec::new();
    }
    let text = fs::read_to_string(&tmp).unwrap_or_default();
    let _ = fs::remove_file(&tmp);
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str::<String>(line).unwrap_or_else(|_| line.to_string()))
        .collect()
}

/// Ждёт повода для следующего цикла: `flags/now`, изменения от наблюдателя
/// или срок полного интервала.
fn wait_for_work(
    cfg: &Config,
    status: &Status,
    pending: &mut HashSet<String>,
    history: &HashMap<String, FolderHistory>,
    last_full: Option<Instant>,
    last_cycle_end: Instant,
    stop: &Arc<AtomicBool>,
) -> Wake {
    let now_flag = paths::flags_dir().join("now");
    let pause_flag = paths::flags_dir().join("pause");
    let base_cooldown = Duration::from_secs(cfg.watch_cooldown_seconds.clamp(30, 3600) as u64);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Wake::Stop;
        }
        if pause_flag.exists() {
            // Внешний цикл покажет статус «пауза» и дождётся снятия флага.
            return Wake::Full;
        }
        if now_flag.exists() {
            let _ = fs::remove_file(&now_flag);
            pending.clear();
            return Wake::Full;
        }
        for folder in take_watch_dirty() {
            if cfg.folders.iter().any(|item| item == &folder) {
                pending.insert(folder);
            }
        }
        let full_interval = match status.get_str("state").as_deref() {
            // Ошибки и офлайн-состояние повторяем через минуту, а не через
            // весь интервал.
            Some("error") | Some("offline") => 60,
            _ => cfg.interval_seconds.max(30) as u64,
        };
        let full_due = last_full
            .map(|at| at.elapsed() >= Duration::from_secs(full_interval))
            .unwrap_or(true);
        if full_due {
            pending.clear();
            return Wake::Full;
        }
        if !pending.is_empty() {
            let now = Instant::now();
            let mut ready: Vec<String> = Vec::new();
            for folder in pending.iter() {
                let ready_at = match history.get(folder) {
                    // Адаптивная пауза: не чаще, чем watchCooldownSeconds, и
                    // не чаще, чем раз в две длительности последнего цикла
                    // этой папки (duty cycle <= ~33%).
                    Some(stat) => {
                        let adaptive = std::cmp::max(base_cooldown, stat.last_duration * 2);
                        stat.last_end + adaptive
                    }
                    None => last_cycle_end + base_cooldown,
                };
                if now >= ready_at {
                    ready.push(folder.clone());
                }
            }
            if !ready.is_empty() {
                ready.sort();
                for folder in &ready {
                    pending.remove(folder);
                }
                return Wake::Partial(ready);
            }
        }
        sleep_cancellable(Duration::from_millis(500), stop);
    }
}

fn clean_stale_locks() {
    let Ok(entries) = fs::read_dir(paths::bisync_dir()) else {
        return;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(files) = fs::read_dir(entry.path()) else {
            continue;
        };
        for file in files.flatten() {
            if file
                .path()
                .extension()
                .map(|ext| ext == "lck")
                .unwrap_or(false)
                && fs::remove_file(file.path()).is_ok()
            {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        log(
            &paths::log_path(),
            &format!("удалено старых блокировок bisync: {removed}"),
        );
    }
}

fn read_resync() -> Option<Value> {
    let path = paths::flags_dir().join("resync");
    if !path.exists() {
        return None;
    }
    let text = fs::read_to_string(&path).unwrap_or_else(|_| "\"all\"".to_string());
    let _ = fs::remove_file(&path);
    Some(serde_json::from_str(&text).unwrap_or_else(|_| json!("all")))
}

fn final_cycle_state(all_ok: bool, has_missing: bool, stopped: bool) -> &'static str {
    if stopped {
        "idle"
    } else if !all_ok {
        "error"
    } else if has_missing {
        "needs-resync"
    } else {
        "idle"
    }
}

fn cycle(
    cfg: &Config,
    status: &mut Status,
    stop: &Arc<AtomicBool>,
    dry_run: bool,
    only: Option<&[String]>,
    history: &mut HashMap<String, FolderHistory>,
    check_quota: bool,
) -> Result<()> {
    // Состояние до цикла нужно, чтобы не повторять уведомление об одной и той
    // же ошибке каждые 10 минут.
    let previous_state = status.get_str("state").unwrap_or_default();
    apply_conflict_requests(status);
    apply_skip_requests();
    // flags/resync читаем только в полном цикле: частичный (по watcher) не
    // должен «съесть» запрос на пересинхронизацию других папок.
    let request = if only.is_none() { read_resync() } else { None };
    let resync_all = request.as_ref().and_then(Value::as_str) == Some("all");
    let resync_set: HashSet<String> = request
        .as_ref()
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();

    if !cfg.require_mount.is_empty() && !platform::mountpoint(Path::new(&cfg.require_mount)) {
        let message = format!(
            "диск {} не смонтирован — синхронизация приостановлена",
            cfg.require_mount
        );
        status.set("state", json!("error"));
        status.set("lastError", json!(message));
        status.set("lastErrorTime", json!(now_iso()));
        status.save()?;
        log(&paths::log_path(), &format!("MOUNT: {message}"));
        if notify_enabled(cfg, "errors") && previous_state != "error" {
            platform::notify("Яндекс.Диск: ошибка", &message);
        }
        return Ok(());
    }

    if let Some(message) = local_space_problem(cfg) {
        status.set("state", json!("error"));
        status.set("lastError", json!(message));
        status.set("lastErrorTime", json!(now_iso()));
        status.save()?;
        log(&paths::log_path(), &format!("SPACE: {message}"));
        if notify_enabled(cfg, "errors") && previous_state != "error" {
            platform::notify("Яндекс.Диск: мало места", &message);
        }
        return Ok(());
    }

    // Свежий cloud-folders.json (обновляется `control refresh-folders`)
    // избавляет от сетевого листинга облака на каждом цикле. Если кэша нет,
    // он устарел или в нём нет какой-то папки — проверяем облако вживую.
    let cloud_cache = cached_remote_dirs(cfg);
    let top: HashSet<String> = match &cloud_cache {
        Some(all) => cache_children(all, ""),
        None => match list_remote_dirs(cfg, "")? {
            Some(list) => list,
            None => {
                let message = "нет связи с облаком";
                status.set("state", json!("offline"));
                status.set("lastError", json!(message));
                status.set("lastErrorTime", json!(now_iso()));
                status.save()?;
                log(&paths::log_path(), &format!("OFFLINE: {message}"));
                if notify_enabled(cfg, "errors") && previous_state != "offline" {
                    platform::notify(
                        "Яндекс.Диск: нет связи",
                        "Нет связи с облаком — повторю попытку через минуту.",
                    );
                }
                return Ok(());
            }
        },
    };

    if check_quota {
        if let Some(quota) = cloud_quota(cfg) {
            if let Some(free) = quota.get("free").and_then(Value::as_u64) {
                status.set("quota", quota.clone());
                if free < MIN_CLOUD_FREE {
                    let message =
                        format!("мало места в облаке: свободно {} МБ", free / (1024 * 1024));
                    status.set("state", json!("error"));
                    status.set("lastError", json!(message));
                    status.set("lastErrorTime", json!(now_iso()));
                    status.save()?;
                    log(&paths::log_path(), &format!("SPACE: {message}"));
                    if notify_enabled(cfg, "errors") && previous_state != "error" {
                        platform::notify("Яндекс.Диск: мало места", &message);
                    }
                    return Ok(());
                }
            } else {
                status.set("quota", quota);
            }
        }
    }

    let mut parent_cache: HashMap<String, HashSet<String>> = HashMap::new();
    parent_cache.insert(String::new(), top.clone());
    let mut pending: Vec<(String, String, PathBuf)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let selected: Option<HashSet<&str>> =
        only.map(|list| list.iter().map(String::as_str).collect());
    for (folder, remote, local) in cfg.folder_pairs() {
        if let Some(selected) = &selected {
            if !selected.contains(folder.as_str()) {
                continue;
            }
        }
        let (parent, leaf) = match folder.rsplit_once('/') {
            Some((parent, leaf)) => (parent.to_string(), leaf.to_string()),
            None => (String::new(), folder.clone()),
        };
        let dirs = if let Some(cached) = parent_cache.get(&parent) {
            cached.clone()
        } else {
            let listed = match &cloud_cache {
                Some(all) => cache_children(all, &parent),
                None => list_remote_dirs(cfg, &parent)?.unwrap_or_default(),
            };
            parent_cache.insert(parent.clone(), listed.clone());
            listed
        };
        if dirs.contains(&leaf) {
            pending.push((folder, remote, local));
        } else {
            missing.push(folder);
        }
    }

    let mut dirs: BTreeSet<String> = top.iter().cloned().collect();
    for folder in &cfg.folders {
        dirs.insert(folder.clone());
    }
    status.set("cloudFolders", json!(dirs.into_iter().collect::<Vec<_>>()));
    status.set("skipped", skipped_summary(cfg));
    status.set("state", json!("idle"));
    status.set("folder", Value::Null);
    // Конфликты не сбрасываем каждый цикл: они должны быть видны в виджете,
    // пока пользователь не очистит их (control clear-conflicts).
    status.save()?;

    for folder in &missing {
        status.folder(folder, "missing", Some("папка не найдена в облаке"), None);
    }
    if !missing.is_empty() {
        status.set(
            "lastError",
            json!(format!("Папки не найдены в облаке: {}", missing.join(", "))),
        );
    }
    let total = pending.len();
    status.set("foldersTotal", json!(total));
    status.set("foldersDone", json!(0));
    if pending.is_empty() {
        let state = final_cycle_state(true, !missing.is_empty(), stop.load(Ordering::Relaxed));
        status.set("state", json!(state));
        status.set("needsResync", json!(missing));
        status.set("cycleFinished", json!(now_iso()));
        status.save()?;
        return Ok(());
    }

    let mut all_ok = true;
    for (index, (folder, remote, local)) in pending.into_iter().enumerate() {
        status.set("foldersDone", json!(index));
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if paths::flags_dir().join("pause").exists() {
            status.set("state", json!("paused"));
            status.save()?;
            return Ok(());
        }
        status.set("folder", json!(folder));
        let folder_started = Instant::now();
        let requested = resync_all || resync_set.contains(&folder);
        let (mut ok, mut error, mut needs) = run_bisync(
            cfg, status, &folder, &remote, &local, requested, dry_run, stop,
        )?;
        if stop.load(Ordering::Relaxed) {
            status.set("folder", Value::Null);
            status.folder(&folder, "idle", None, None);
            break;
        }

        // Файл могли изменить во время передачи (активные журналы, сессии,
        // сборки). rclone в этом случае роняет весь проход, хотя достаточно
        // повторить его — не ждём следующий цикл.
        if !ok && !dry_run && transient_error(&error) && !stop.load(Ordering::Relaxed) {
            log(
                &paths::log_path(),
                &format!("RETRY [{folder}] файл менялся во время передачи, повтор через 10 с"),
            );
            sleep_cancellable(Duration::from_secs(10), stop);
            let (retry_ok, retry_error, retry_needs) = run_bisync(
                cfg, status, &folder, &remote, &local, requested, dry_run, stop,
            )?;
            ok = retry_ok;
            error = retry_error;
            needs = retry_needs;
        }

        if !ok
            && needs
            && !requested
            && !dry_run
            && !stop.load(Ordering::Relaxed)
            && !hold_path(&folder).exists()
        {
            log(
                &paths::log_path(),
                &format!("RETRY [{folder}] требуется resync, повторяю автоматически (однократно)"),
            );
            let (retry_ok, retry_error, retry_needs) =
                run_bisync(cfg, status, &folder, &remote, &local, true, dry_run, stop)?;
            ok = retry_ok;
            error = retry_error;
            needs = retry_needs;
            if !ok {
                let _ = fs::write(hold_path(&folder), now_iso());
            }
        }
        if stop.load(Ordering::Relaxed) {
            status.set("folder", Value::Null);
            status.folder(&folder, "idle", None, None);
            break;
        }

        if ok {
            let _ = fs::remove_file(hold_path(&folder));
            status.folder(&folder, "ok", None, None);
            status.set("lastOk", json!(now_iso()));
            status.set("lastError", Value::Null);
        } else {
            all_ok = false;
            let state = if needs { "needs-resync" } else { "error" };
            status.folder(&folder, state, Some(&error), None);
            status.set("lastError", json!(error));
            status.set("lastErrorTime", json!(now_iso()));
        }
        history.insert(
            folder.clone(),
            FolderHistory {
                last_end: Instant::now(),
                last_duration: folder_started.elapsed(),
            },
        );
    }

    status.set("foldersDone", json!(total));
    let final_state = final_cycle_state(all_ok, !missing.is_empty(), stop.load(Ordering::Relaxed));
    status.set("state", json!(final_state));
    status.set("needsResync", json!(missing));
    if all_ok && !missing.is_empty() {
        // Не теряем предупреждение о ненайденных папках после успешных
        // проходов по остальным: успешный folder() очищает lastError.
        status.set(
            "lastError",
            json!(format!("Папки не найдены в облаке: {}", missing.join(", "))),
        );
        status.set("lastErrorTime", json!(now_iso()));
    }
    status.set("cycleFinished", json!(now_iso()));
    apply_conflict_requests(status);
    status.save()?;
    if !all_ok && notify_enabled(cfg, "errors") && previous_state != "error" {
        let message = status
            .get_str("lastError")
            .unwrap_or_else(|| "ошибка синхронизации".to_string());
        platform::notify("Яндекс.Диск: ошибка", &message);
    }
    Ok(())
}

/// Убирает ANSI-последовательности цвета из сообщения rclone.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            for next in chars.by_ref() {
                if next == 'm' {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Признак того, что rclone разрешил конфликт: на INFO он пишет
/// «The winner is: PathN» или «A winner could not be determined.».
/// Строку «New or changed in both paths» не считаем: она приходит и для
/// файлов, которые затем оказались идентичными, и даёт дубли.
fn is_conflict_message(message_lower: &str) -> bool {
    message_lower.contains("the winner is: path")
        || message_lower.contains("a winner could not be determined")
}

/// Конфликт в режиме `none`: rclone не выбирает победителя, а переименовывает
/// обе копии (`Moved (server-side) to: file.conflict1` и `...conflict2`).
/// Такие строки нужно показывать в виджете, иначе ручной режим был бы «тихим».
fn is_unresolved_conflict(message_lower: &str, suffixes: &[String]) -> bool {
    if !message_lower.contains("moved (server-side) to:") {
        return false;
    }
    suffixes.iter().any(|suffix| {
        let suffix = suffix.trim().to_lowercase();
        !suffix.is_empty() && message_lower.contains(&format!(".{suffix}"))
    })
}

/// Дописывает найденные конфликты в историю `conflicts.json`
/// (не более 200 записей), чтобы они не терялись после цикла.
/// Добавляет исключения из конфига и обязательные `.git/**`, чтобы git
/// никогда не попадал в синхронизацию (конфликты внутри `.git` ломают репозиторий).
fn push_excludes(args: &mut Vec<String>, cfg: &Config) {
    let mut patterns = cfg.excludes.clone();
    for required in [".git/**", "**/.git/**"] {
        if !patterns.iter().any(|item| item == required) {
            patterns.push(required.to_string());
        }
    }
    for pattern in patterns {
        args.push("--exclude".into());
        args.push(pattern);
    }
}

fn save_conflicts(conflicts: &[Value]) {
    let path = paths::conflicts_path();
    let mut history: Vec<Value> = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("conflicts").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    history.extend(conflicts.iter().cloned());
    if history.len() > 200 {
        let start = history.len() - 200;
        history.drain(..start);
    }
    let data = json!({"updated": now_iso(), "conflicts": history});
    if let Ok(mut text) = serde_json::to_string_pretty(&data) {
        text.push('\n');
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, text).is_ok() {
            let _ = yandex_rclone_core::replace_file(&tmp, &path);
        }
    }
}

fn notify_enabled(cfg: &Config, key: &str) -> bool {
    cfg.notify.get(key).and_then(Value::as_bool).unwrap_or(true)
}

fn notify_conflicts(cfg: &Config) -> bool {
    notify_enabled(cfg, "conflicts")
}

/// Обрабатывает запросы `clear-conflicts` и `dismiss-conflict`: демон держит
/// статус в памяти и иначе перезапишет очищенный список своим.
fn apply_conflict_requests(status: &mut Status) {
    let dir = paths::flags_dir();
    let clear = dir.join("clear-conflicts");
    if clear.exists() {
        let _ = fs::remove_file(&clear);
        status.set("conflicts", json!([]));
        status.set("conflictCount", json!(0));
    }
    let dismiss = dir.join("dismiss-conflicts");
    let Ok(text) = fs::read_to_string(&dismiss) else {
        return;
    };
    let _ = fs::remove_file(&dismiss);
    let Ok(Value::Array(keys)) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let pairs: Vec<(String, String)> = keys
        .iter()
        .filter_map(|key| {
            let pair = key.as_array()?;
            Some((
                pair.first()?.as_str()?.to_string(),
                pair.get(1)?.as_str()?.to_string(),
            ))
        })
        .collect();
    if pairs.is_empty() {
        return;
    }
    let mut list = status
        .data
        .get("conflicts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    list.retain(|entry| {
        let folder = entry
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let path = entry
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default();
        !pairs
            .iter()
            .any(|(item_folder, item_path)| item_folder == folder && item_path == path)
    });
    status.set("conflictCount", json!(list.len()));
    status.set("conflicts", Value::Array(list));
}

/// Сбрасывает skip.json по флагу от `control retry-skipped`: control не пишет
/// skip.json напрямую, чтобы не перезаписать его параллельным сохранением демона.
fn apply_skip_requests() {
    let flag = paths::flags_dir().join("retry-skipped");
    if flag.exists() {
        let _ = fs::remove_file(&flag);
        let _ = fs::remove_file(paths::skip_path());
    }
}

/// Ближайший существующий предок localRoot: если папка ещё не создана,
/// свободное место проверяем на диске её родителя, а не отключаем проверку.
fn space_check_path(cfg: &Config) -> PathBuf {
    let root = cfg.local_root_path();
    root.ancestors()
        .find(|path| path.exists())
        .map(Path::to_path_buf)
        .unwrap_or(root)
}

fn local_space_problem(cfg: &Config) -> Option<String> {
    let free = fs2::available_space(space_check_path(cfg)).ok()?;
    if free < MIN_LOCAL_FREE {
        Some(format!(
            "мало места на диске: свободно {} МБ",
            free / (1024 * 1024)
        ))
    } else {
        None
    }
}

/// Квота облака через `rclone about`. Ошибки/неподдерживаемый backend
/// игнорируем: это дополнительная защита, а не обязательное условие.
fn cloud_quota(cfg: &Config) -> Option<Value> {
    let args = vec![
        "about".to_string(),
        format!("{}:", cfg.remote),
        "--json".to_string(),
    ];
    let output = run_rclone(&args, 20).ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice::<Value>(&output.stdout).ok()
}

/// Ошибки, которые обычно означают «файл менялся во время передачи».
fn transient_error(error: &str) -> bool {
    let low = error.to_lowercase();
    low.contains("source file is being updated")
        || low.contains("corrupted on transfer")
        || low.contains("md5 hashes differ")
        // Проверка потенциальных конфликтов в bisync штатно пишет «md5 differ»
        // для файлов, изменённых с обеих сторон. Это не сбой синхронизации.
        || low.contains("md5 differ")
        || low.contains("failed to calculate src hash")
        || (low.contains("failed to open") && low.contains("cannot find the file specified"))
        // Объект исчез в облаке между листингом и копированием (удалён с
        // другого устройства): повторный проход видит актуальный листинг.
        || low.contains("[404 - disknotfounderror]")
        || low.contains("disknotfounderror")
}

fn skipped_summary(cfg: &Config) -> Value {
    let data = skip::load(&paths::skip_path());
    let mut out = Vec::new();
    for (folder, entries) in &data {
        for entry in entries {
            if entry.permanent || entry.count >= cfg.skip_after_failures {
                out.push(json!({
                    "folder": folder,
                    "path": entry.path,
                    "count": entry.count,
                    "lastError": entry.last_error,
                    "lastSeen": entry.last_seen,
                }));
            }
        }
    }
    Value::Array(out)
}

fn run_bisync(
    cfg: &Config,
    status: &mut Status,
    folder: &str,
    remote: &str,
    local: &Path,
    resync: bool,
    dry_run: bool,
    stop: &Arc<AtomicBool>,
) -> Result<(bool, String, bool)> {
    fs::create_dir_all(local)?;
    let slug = slugify(folder);
    let workdir = paths::bisync_dir().join(&slug);
    fs::create_dir_all(&workdir)?;
    let marker = paths::first_run_dir().join(format!("{slug}.done"));
    let first_run = !marker.exists();

    let mut args: Vec<String> = vec![
        "bisync".into(),
        remote.into(),
        local.to_string_lossy().into_owned(),
        "--conflict-resolve".into(),
        cfg.conflict_resolve.clone(),
        "--conflict-loser".into(),
        cfg.conflict_loser.clone(),
        "--recover".into(),
        "--resilient".into(),
        "--modify-window".into(),
        cfg.modify_window.clone(),
        "--retries".into(),
        "5".into(),
        "--retries-sleep".into(),
        "10s".into(),
        "--low-level-retries".into(),
        "20".into(),
        "--contimeout".into(),
        "30s".into(),
        "--timeout".into(),
        "2m".into(),
        "--transfers".into(),
        cfg.transfers.to_string(),
        "--checkers".into(),
        cfg.checkers.to_string(),
        "--workdir".into(),
        workdir.to_string_lossy().into_owned(),
        "--use-json-log".into(),
        "--stats".into(),
        "1s".into(),
        "--stats-log-level".into(),
        "NOTICE".into(),
        "--log-level".into(),
        // INFO нужен, чтобы rclone сообщал о разрешённых конфликтах
        // («The winner is: PathN»): на NOTICE эти строки не выводятся.
        "INFO".into(),
        "--no-update-dir-modtime".into(),
    ];
    if cfg.create_empty_dirs {
        args.push("--create-empty-src-dirs".into());
    }
    if cfg.track_renames && !resync && !first_run {
        args.extend([
            "--track-renames".into(),
            // modtime не хеширует все файлы на каждом цикле (в отличие от
            // hash/md5 — главный источник нагрузки); hash можно включить
            // в настройках, если важнее точность поиска переименований.
            "--track-renames-strategy".into(),
            cfg.track_renames_strategy.clone(),
            "--max-delete-renames-aware".into(),
        ]);
    }
    if cfg.conflict_loser == "pathname" && !cfg.conflict_suffix.is_empty() {
        args.push("--conflict-suffix".into());
        args.push(cfg.conflict_suffix.clone());
    }
    if cfg.tpslimit > 0 {
        args.push("--tpslimit".into());
        args.push(cfg.tpslimit.to_string());
        args.push("--tpslimit-burst".into());
        args.push(cfg.tpslimit.to_string());
    }
    if !cfg.max_lock.is_empty() {
        args.push("--max-lock".into());
        args.push(cfg.max_lock.clone());
    }
    if !cfg.bwlimit.is_empty() {
        args.push("--bwlimit".into());
        args.push(cfg.bwlimit.clone());
    }
    push_excludes(&mut args, cfg);
    let skip_data = skip::load(&paths::skip_path());
    let restrict_names = platform::local_fs_type(local).contains("ntfs");
    for pattern in skip::skipped_paths(&skip_data, folder, cfg.skip_after_failures) {
        for exclude in skip::skip_excludes(&pattern, restrict_names) {
            args.push("--exclude".into());
            args.push(exclude);
        }
    }
    if resync || first_run {
        args.extend(["--resync".into(), "--resync-mode".into(), "newer".into()]);
    }
    if cfg.max_delete > 0 {
        args.push("--max-delete".into());
        args.push(cfg.max_delete.to_string());
    }
    if !cfg.max_delete_size.is_empty() {
        args.push("--max-delete-size".into());
        args.push(cfg.max_delete_size.clone());
    }
    if dry_run {
        args.push("--dry-run".into());
    }

    let mode = if resync || first_run { " (resync)" } else { "" };
    let dry = if dry_run { " (dry-run)" } else { "" };
    log(
        &paths::log_path(),
        &format!(
            "START [{folder}] {remote} <-> {}{mode}{dry}",
            local.display()
        ),
    );
    status.set("state", json!("syncing"));
    status.set("folder", json!(folder));
    status.set("percent", Value::Null);
    status.set("speed", Value::Null);
    status.set("eta", Value::Null);
    status.set("transfers", json!(0));
    status.set("errors", json!(0));
    status.set("lastAttempt", json!(now_iso()));
    status.folder(folder, "syncing", None, None);
    status.save()?;

    let mut command = Command::new(rclone_path());
    command
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .context("не удалось запустить rclone bisync")?;
    let pid = child.id();
    let stderr = child.stderr.take().unwrap();
    let reader = BufReader::new(stderr);

    let timed_out = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    let last_file = Arc::new(Mutex::new(String::new()));
    let is_resync = resync || first_run;

    let watchdog = {
        let stop = stop.clone();
        let timed_out = timed_out.clone();
        let done = done.clone();
        let last_activity = last_activity.clone();
        let last_file = last_file.clone();
        let cfg = cfg.clone();
        let folder = folder.to_string();
        std::thread::spawn(move || {
            let start = Instant::now();
            while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                if done.load(Ordering::Relaxed) {
                    break;
                }
                if stop.load(Ordering::Relaxed) {
                    platform::terminate(pid);
                    break;
                }
                if !is_resync
                    && cfg.max_run_minutes > 0
                    && start.elapsed() >= Duration::from_secs(cfg.max_run_minutes as u64 * 60)
                {
                    timed_out.store(true, Ordering::Relaxed);
                    log(
                        &paths::log_path(),
                        &format!(
                            "TIMEOUT [{folder}] проход идёт дольше {} мин — прерываю",
                            cfg.max_run_minutes
                        ),
                    );
                    platform::terminate(pid);
                    break;
                }
                if cfg.stall_minutes > 0 {
                    let idle = last_activity.lock().unwrap().elapsed();
                    if idle >= Duration::from_secs(cfg.stall_minutes as u64 * 60) {
                        timed_out.store(true, Ordering::Relaxed);
                        let file = last_file.lock().unwrap().clone();
                        let where_ = if file.is_empty() {
                            String::new()
                        } else {
                            format!(" (файл: {file})")
                        };
                        log(
                            &paths::log_path(),
                            &format!(
                                "STALL [{folder}] нет прогресса {} мин{where_} — прерываю проход",
                                cfg.stall_minutes
                            ),
                        );
                        platform::terminate(pid);
                        break;
                    }
                }
            }
        })
    };

    let mut errors: Vec<String> = Vec::new();
    let mut failed_paths: Vec<String> = Vec::new();
    let mut conflicts: Vec<Value> = Vec::new();
    let resolve_none = cfg.conflict_resolve == "none";
    let conflict_suffixes: Vec<String> = cfg
        .conflict_suffix
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    let mut needs_resync = false;
    let mut empty_local = false;
    let mut empty_remote = false;
    let mut safety_abort = false;
    let mut last_progress: Option<(u64, u64, u64)> = None;
    // Частые записи status.json (раз в секунду) не нужны: виджету хватает 3 с.
    let mut last_status_save = Instant::now() - Duration::from_secs(10);

    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.is_empty() {
            continue;
        }
        if line.starts_with('{') {
            let Ok(record) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(stats) = record.get("stats").and_then(Value::as_object) {
                let bytes = stats.get("bytes").and_then(Value::as_u64).unwrap_or(0);
                let transfers = stats.get("transfers").and_then(Value::as_u64).unwrap_or(0);
                let checks = stats.get("checks").and_then(Value::as_u64).unwrap_or(0);
                if let Some(first) = stats
                    .get("transferring")
                    .and_then(Value::as_array)
                    .and_then(|list| list.first())
                {
                    if let Some(name) = first.get("name").and_then(Value::as_str) {
                        *last_file.lock().unwrap() = name.to_string();
                    }
                }
                let progress = (bytes, transfers, checks);
                if last_progress != Some(progress) {
                    last_progress = Some(progress);
                    *last_activity.lock().unwrap() = Instant::now();
                }
                let total = stats.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
                let percent = if total > 0 {
                    Some(((bytes as f64) * 100.0 / (total as f64)).min(100.0))
                } else {
                    None
                };
                status.set("percent", percent.map(|p| json!(p)).unwrap_or(Value::Null));
                status.set("speed", stats.get("speed").cloned().unwrap_or(Value::Null));
                status.set("eta", stats.get("eta").cloned().unwrap_or(Value::Null));
                status.set("transfers", json!(transfers));
                status.set(
                    "errors",
                    json!(stats.get("errors").and_then(Value::as_u64).unwrap_or(0)),
                );
                status.folder(folder, "syncing", None, percent);
                if last_status_save.elapsed() >= Duration::from_secs(3) {
                    last_status_save = Instant::now();
                    apply_conflict_requests(status);
                    let _ = status.save();
                }
                continue;
            }

            let level = record
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let message = record
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let msg_low = message.to_lowercase();
            let clean_message = strip_ansi(&message);
            if msg_low.contains("empty current path2") {
                empty_local = true;
            }
            if msg_low.contains("empty current path1") {
                empty_remote = true;
            }
            if matches!(level.as_str(), "error" | "critical" | "fatal") && !message.is_empty() {
                let transient = transient_error(&message);
                errors.push(clean_message.clone());
                if msg_low.contains("failed to open source object") {
                    if let Some(obj) = record.get("object").and_then(Value::as_str) {
                        if !obj.is_empty() {
                            failed_paths.push(obj.to_string());
                        }
                    }
                }
                if transient {
                    // Файл менялся во время передачи — проход будет повторён,
                    // не показываем это как ошибку синхронизации.
                    log(
                        &paths::log_path(),
                        &format!("WARN [{folder}] {clean_message}"),
                    );
                } else {
                    status.set("lastError", json!(clean_message));
                    status.set("lastErrorTime", json!(now_iso()));
                    status.folder(folder, "error", Some(&clean_message), None);
                    log(
                        &paths::log_path(),
                        &format!("ERROR [{folder}] {clean_message}"),
                    );
                }
            }
            let unresolved = resolve_none && is_unresolved_conflict(&msg_low, &conflict_suffixes);
            if (is_conflict_message(&msg_low) || unresolved) && conflicts.len() < 100 {
                let object = record
                    .get("object")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                // В режиме none rclone переименовывает обе копии и пишет две
                // строки (conflict1 и conflict2) — фиксируем конфликт один раз.
                let already = conflicts.iter().any(|item| {
                    item.get("folder").and_then(Value::as_str) == Some(folder)
                        && item.get("path").and_then(Value::as_str) == Some(object.as_str())
                });
                if !already {
                    let message = if unresolved {
                        let suffix = conflict_suffixes
                            .first()
                            .map(String::as_str)
                            .unwrap_or("conflict");
                        format!("Конфликт: обе версии сохранены рядом (.{suffix}1/.{suffix}2)")
                    } else {
                        clean_message.clone()
                    };
                    conflicts.push(json!({
                        "folder": folder,
                        "time": now_iso(),
                        "path": object,
                        "message": message,
                    }));
                    log(
                        &paths::log_path(),
                        &format!(
                            "CONFLICT [{folder}] {}{}",
                            if object.is_empty() {
                                String::new()
                            } else {
                                format!("{object}: ")
                            },
                            message
                        ),
                    );
                }
            }
            if msg_low.contains("safety abort") {
                safety_abort = true;
                errors.push(line.clone());
            }
            if msg_low.contains("bisync critical error")
                || msg_low.contains("cannot find prior listing")
                || msg_low.contains("bisync aborted")
            {
                needs_resync = true;
                errors.push(line.clone());
            }
        } else {
            log(&paths::log_path(), &format!("[{folder}] {line}"));
            let low = line.to_lowercase();
            if low.contains("empty current path2") {
                empty_local = true;
            }
            if low.contains("empty current path1") {
                empty_remote = true;
            }
            if low.contains("safety abort") {
                safety_abort = true;
                errors.push(line.clone());
            }
            if low.contains("critical") || low.contains("aborted") || low.contains("error") {
                errors.push(line.clone());
                if low.contains("critical") || low.contains("aborted") {
                    needs_resync = true;
                }
            }
        }
    }

    let code = child.wait().context("rclone bisync не завершился")?;
    done.store(true, Ordering::Relaxed);
    let _ = watchdog.join();

    if stop.load(Ordering::Relaxed) {
        log(
            &paths::log_path(),
            &format!("STOP [{folder}] синхронизация прервана остановкой демона"),
        );
        return Ok((false, "остановлено".to_string(), false));
    }
    if timed_out.load(Ordering::Relaxed) {
        let file = last_file.lock().unwrap().clone();
        if !file.is_empty() {
            let mut data = skip::load(&paths::skip_path());
            let newly = skip::record_failures(
                &mut data,
                folder,
                &[file.clone()],
                "зависание при передаче",
                cfg.skip_after_failures,
            );
            skip::save(&paths::skip_path(), &data);
            if newly.iter().any(|entry| entry.path == file) {
                log(
                    &paths::log_path(),
                    &format!("SKIP [{folder}] {file} — зависание при передаче, исключён из синхронизации"),
                );
            } else {
                log(
                    &paths::log_path(),
                    &format!(
                        "STALL [{folder}] {file} — зависание при передаче, попытка будет повторена"
                    ),
                );
            }
        }
        let message = "проход прерван: зависание запроса или превышен лимит времени";
        log(&paths::log_path(), &format!("TIMEOUT [{folder}] {message}"));
        return Ok((false, message.to_string(), false));
    }

    let summary = errors
        .last()
        .cloned()
        .unwrap_or_else(|| format!("rclone завершился с кодом {:?}", code.code()));
    let mut needs = needs_resync;
    if summary.to_lowercase().contains("max delete")
        || summary.to_lowercase().contains("max-delete")
    {
        needs = false;
    }

    let invalid_error = errors.iter().any(|error| {
        let low = error.to_lowercase();
        low.contains("invalid argument") && low.contains(".partial")
    });
    if invalid_error && !dry_run {
        if let Some(files) = list_remote_files(remote)? {
            let mut bad: Vec<String> = Vec::new();
            for relative in files {
                if skip::invalid_component(&relative).is_some() {
                    bad.push(relative);
                }
            }
            if !bad.is_empty() {
                let mut data = skip::load(&paths::skip_path());
                for relative in &bad {
                    let (_, reason) = skip::invalid_component(relative).unwrap();
                    skip::record_invalid(&mut data, folder, relative, &reason);
                    log(
                        &paths::log_path(),
                        &format!("SKIP [{folder}] {relative} — {reason}; файл не синхронизируется"),
                    );
                }
                skip::save(&paths::skip_path(), &data);
                needs = true;
            }
        }
    }

    if empty_local && !resync && !dry_run {
        if cfg.delete_empty_folders {
            return mirror_empty_folder(cfg, status, folder, remote, local, dry_run, stop);
        }
        // Иначе bisync мог бы принять пустую локальную папку за массовое
        // удаление и удалить облако. Останавливаемся до выяснения причины.
        let reason =
            "локальная папка пуста — синхронизация приостановлена (deleteEmptyFolders=false)";
        log(&paths::log_path(), &format!("EMPTY [{folder}] {reason}"));
        return Ok((false, reason.to_string(), false));
    }
    if empty_remote && !resync && !dry_run {
        let reason = "облачная папка пуста — синхронизация приостановлена";
        log(&paths::log_path(), &format!("EMPTY [{folder}] {reason}"));
        return Ok((false, reason.to_string(), false));
    }

    let unique: Vec<String> = {
        let mut set = BTreeSet::new();
        for path in &failed_paths {
            set.insert(path.clone());
        }
        set.into_iter().collect()
    };
    if !unique.is_empty() && unique.len() <= 5 {
        let mut data = skip::load(&paths::skip_path());
        let newly = skip::record_failures(
            &mut data,
            folder,
            &unique,
            &summary,
            cfg.skip_after_failures,
        );
        skip::save(&paths::skip_path(), &data);
        for entry in &newly {
            log(
                &paths::log_path(),
                &format!(
                    "SKIP [{folder}] {} — {} ошибок, исключён",
                    entry.path, entry.count
                ),
            );
        }
        if !newly.is_empty() {
            needs = true;
        }
    }

    if !conflicts.is_empty() {
        // Сливаем с уже показанными конфликтами (они живут до clear-conflicts).
        let mut merged: Vec<Value> = status
            .data
            .get("conflicts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let key = |item: &Value| {
            (
                item.get("folder")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                item.get("path")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                item.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        for item in &conflicts {
            let item_key = key(item);
            merged.retain(|existing| key(existing) != item_key);
            merged.push(item.clone());
        }
        if merged.len() > 100 {
            let start = merged.len() - 100;
            merged.drain(..start);
        }
        status.set("conflicts", Value::Array(merged.clone()));
        status.set("conflictCount", json!(merged.len()));
        save_conflicts(&conflicts);
        if notify_conflicts(cfg) {
            let first = conflicts
                .first()
                .and_then(|item| item.get("path"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let body = if conflicts.len() == 1 {
                format!("Конфликт в «{folder}»: {first}")
            } else {
                format!(
                    "Конфликтов: {} (папка «{folder}»), например: {first}",
                    conflicts.len()
                )
            };
            platform::notify("Яндекс.Диск: конфликт", &body);
        }
    }
    let _ = safety_abort;

    if code.success() {
        // Проход целиком удался: счётчики временных сбоев, которые ещё не
        // дошли до порога и не исключены, больше не актуальны. Иначе редкие
        // гонки (404, файл занят) копились бы месяцами и файл однажды
        // исключили бы из синхронизации зря.
        let mut data = skip::load(&paths::skip_path());
        if data.contains_key(folder) {
            let threshold = cfg.skip_after_failures;
            let empty = match data.get_mut(folder) {
                Some(entries) => {
                    entries.retain(|entry| entry.permanent || entry.count >= threshold);
                    entries.is_empty()
                }
                None => false,
            };
            if empty {
                data.remove(folder);
            }
            skip::save(&paths::skip_path(), &data);
        }
        if !dry_run {
            let _ = fs::create_dir_all(paths::first_run_dir());
            let _ = fs::write(&marker, now_iso());
        }
        log(&paths::log_path(), &format!("OK [{folder}]"));
        return Ok((true, String::new(), false));
    }
    log(
        &paths::log_path(),
        &format!("FAIL [{folder}] code={:?}: {summary}", code.code()),
    );
    Ok((false, summary, needs))
}

fn mirror_delete_limit(cfg: &Config) -> i64 {
    if cfg.max_delete > 0 {
        cfg.max_delete
    } else {
        EMPTY_MIRROR_MAX_DELETE
    }
}

/// Аргументы одностороннего зеркала local -> remote для случая, когда
/// локальная папка очищена полностью. Вынесено отдельно, чтобы тесты
/// проверяли наличие destructive-защит.
fn mirror_sync_args(cfg: &Config, local: &Path, remote: &str, dry_run: bool) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "sync".into(),
        local.to_string_lossy().into_owned(),
        remote.into(),
        "--log-level".into(),
        "NOTICE".into(),
    ];
    push_excludes(&mut args, cfg);
    if !cfg.max_delete_size.is_empty() {
        args.push("--max-delete-size".into());
        args.push(cfg.max_delete_size.clone());
    }
    args.push("--max-delete".into());
    args.push(mirror_delete_limit(cfg).to_string());
    if dry_run {
        args.push("--dry-run".into());
    }
    args
}

fn mirror_empty_folder(
    cfg: &Config,
    status: &mut Status,
    folder: &str,
    remote: &str,
    local: &Path,
    dry_run: bool,
    stop: &Arc<AtomicBool>,
) -> Result<(bool, String, bool)> {
    // Дополнительная защита от ложной «пустой папки»: если корень или сама
    // папка недоступны как каталог, ничего в облаке не удаляем.
    let local_root = cfg.local_root_path();
    if !local_root.is_dir() || !local.is_dir() {
        let reason = "локальная папка недоступна — удаление в облаке отменено";
        log(&paths::log_path(), &format!("EMPTY [{folder}] {reason}"));
        return Ok((false, reason.to_string(), false));
    }
    let max_delete = mirror_delete_limit(cfg);
    if !dry_run {
        // Сначала считаем файлы в облаке: --max-delete у rclone срабатывает
        // уже после части удалений. Если файлов больше лимита, не удаляем
        // ничего. Не смогли посчитать — тоже отказываемся от удаления.
        let count = match list_remote_files(remote)? {
            Some(files) => files.len() as i64,
            None => {
                let reason = "не удалось оценить число файлов в облаке — удаление отменено";
                log(&paths::log_path(), &format!("EMPTY [{folder}] {reason}"));
                return Ok((false, reason.to_string(), false));
            }
        };
        if count > max_delete {
            let reason = format!(
                "в облаке {count} файлов — больше лимита удаления {max_delete}; удаление отменено"
            );
            log(&paths::log_path(), &format!("EMPTY [{folder}] {reason}"));
            return Ok((false, reason, false));
        }
    }
    log(
        &paths::log_path(),
        &format!(
            "EMPTY [{folder}] локальная папка пуста — {} содержимое в облаке",
            if dry_run {
                "проверяю удаление"
            } else {
                "удаляю"
            }
        ),
    );
    let args = mirror_sync_args(cfg, local, remote, dry_run);
    let output = run_rclone(&args, 1800)?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let summary = err
            .lines()
            .last()
            .unwrap_or("sync завершился с ошибкой")
            .to_string();
        log(
            &paths::log_path(),
            &format!("EMPTY-FAIL [{folder}] {summary}"),
        );
        return Ok((false, summary, false));
    }
    if dry_run {
        log(
            &paths::log_path(),
            &format!("EMPTY-DRY-RUN [{folder}] удаление не выполнялось"),
        );
        return Ok((true, String::new(), false));
    }
    let result = run_bisync(cfg, status, folder, remote, local, true, dry_run, stop)?;
    if result.0 {
        log(
            &paths::log_path(),
            &format!("EMPTY-OK [{folder}] удалено в облаке"),
        );
    }
    Ok(result)
}

fn cached_remote_dirs(cfg: &Config) -> Option<HashSet<String>> {
    let path = paths::cloud_cache();
    let modified = fs::metadata(&path).ok()?.modified().ok()?;
    if modified.elapsed().ok()? > Duration::from_secs(CLOUD_CACHE_TTL_SECS) {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    let items: Vec<String> = serde_json::from_str(&text).ok()?;
    let all: HashSet<String> = items
        .into_iter()
        .map(|item| item.trim().trim_matches('/').to_string())
        .filter(|item| !item.is_empty())
        .collect();
    if all.is_empty() {
        return None;
    }
    for (folder, _, _) in cfg.folder_pairs() {
        let folder = folder.trim_matches('/');
        if !all.contains(folder)
            && !all
                .iter()
                .any(|entry| entry.starts_with(&format!("{folder}/")))
        {
            return None;
        }
    }
    Some(all)
}

fn cache_children(all: &HashSet<String>, parent: &str) -> HashSet<String> {
    let parent = parent.trim_matches('/');
    let prefix = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent}/")
    };
    all.iter()
        .filter_map(|entry| entry.strip_prefix(&prefix))
        .filter_map(|rest| rest.split('/').next())
        .filter(|name| !name.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn list_remote_dirs(cfg: &Config, prefix: &str) -> Result<Option<HashSet<String>>> {
    let target = cfg.remote_path(prefix);
    let mut args: Vec<String> = vec![
        "lsf".into(),
        target,
        "--dirs-only".into(),
        "--max-depth".into(),
        "1".into(),
    ];
    push_excludes(&mut args, cfg);
    let output = run_rclone(&args, 60)?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(Some(
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.trim_end_matches('/').to_string())
            .collect(),
    ))
}

fn list_remote_files(remote: &str) -> Result<Option<Vec<String>>> {
    let args: Vec<String> = vec![
        "lsf".into(),
        remote.into(),
        "--files-only".into(),
        "-R".into(),
        "--log-level".into(),
        "ERROR".into(),
    ];
    let output = run_rclone(&args, 600)?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(ToString::to_string)
            .collect(),
    ))
}

fn run_rclone(args: &[String], timeout_secs: u64) -> Result<Output> {
    #[cfg(target_os = "linux")]
    {
        let mut command = Command::new("timeout");
        command
            .arg(format!("{timeout_secs}s"))
            .arg(rclone_path())
            .args(args);
        return command.output().context("не удалось запустить rclone");
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut command = Command::new(rclone_path());
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let child = command.spawn().context("не удалось запустить rclone")?;
        let pid = child.id();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let timer = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));
            while !flag.load(Ordering::Relaxed) {
                if Instant::now() >= deadline {
                    platform::terminate(pid);
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let output = child.wait_with_output().context("rclone не завершился")?;
        done.store(true, Ordering::Relaxed);
        let _ = timer.join();
        Ok(output)
    }
}

fn rclone_path() -> String {
    platform::rclone_path()
}

fn slugify(name: &str) -> String {
    let replaced = name.replace('/', "__");
    let mut slug = String::new();
    let mut last_underscore = false;
    for ch in replaced.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' || ch == '-' {
            slug.push(ch);
            last_underscore = false;
        } else if !last_underscore {
            slug.push('_');
            last_underscore = true;
        }
    }
    let slug: String = slug.chars().take(60).collect();
    let mut hasher = Sha1::new();
    hasher.update(name.as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{slug}-{}", &digest[..8])
}

fn hold_path(folder: &str) -> PathBuf {
    paths::bisync_dir()
        .join(slugify(folder))
        .join(".auto-resync-failed")
}

#[cfg(test)]
mod tests {
    use super::{final_cycle_state, mirror_sync_args, space_check_path, transient_error};
    use std::path::Path;
    use yandex_rclone_core::config::Config;

    fn arg_value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
        args.iter()
            .position(|item| item == key)
            .and_then(|index| args.get(index + 1))
            .map(String::as_str)
    }

    #[test]
    fn mirror_args_always_cap_deletions_and_honour_dry_run() {
        let cfg = Config {
            max_delete: 7,
            max_delete_size: "1G".into(),
            ..Config::default()
        };
        let args = mirror_sync_args(&cfg, Path::new("/tmp/local"), "yandex:Docs", true);
        assert_eq!(args[0], "sync");
        assert_eq!(arg_value(&args, "--max-delete"), Some("7"));
        assert_eq!(arg_value(&args, "--max-delete-size"), Some("1G"));
        assert!(args.iter().any(|item| item == "--dry-run"));
        assert!(args.iter().any(|item| item == ".git/**"));

        let cfg = Config {
            max_delete: 0,
            ..Config::default()
        };
        let args = mirror_sync_args(&cfg, Path::new("/tmp/local"), "yandex:Docs", false);
        let expected = super::EMPTY_MIRROR_MAX_DELETE.to_string();
        assert_eq!(arg_value(&args, "--max-delete"), Some(expected.as_str()));
        assert!(!args.iter().any(|item| item == "--dry-run"));
    }

    #[test]
    fn space_check_expands_tilde() {
        let cfg = Config {
            local_root: "~/__yandex_rclone_missing_test__".into(),
            ..Config::default()
        };
        let path = space_check_path(&cfg);
        assert!(path.is_absolute());
        assert!(!path.to_string_lossy().starts_with('~'));
    }

    #[test]
    fn final_state_reflects_errors_and_missing_folders() {
        assert_eq!(final_cycle_state(true, false, false), "idle");
        assert_eq!(final_cycle_state(true, true, false), "needs-resync");
        assert_eq!(final_cycle_state(false, false, false), "error");
        assert_eq!(final_cycle_state(false, true, true), "idle");
    }

    #[test]
    fn disk_not_found_is_transient() {
        assert!(transient_error(
            "Failed to copy: failed to open source object: [404 - DiskNotFoundError] Resource not found. (Не удалось найти запрошенный ресурс.)"
        ));
    }

    #[test]
    fn source_changed_is_transient() {
        assert!(transient_error("source file is being updated"));
        assert!(transient_error("corrupted on transfer: md5 hashes differ"));
        assert!(transient_error("md5 differ"));
    }

    #[test]
    fn strips_ansi() {
        assert_eq!(
            super::strip_ansi("\u{1b}[32mThe winner is: Path2\u{1b}[0m"),
            "The winner is: Path2"
        );
    }

    #[test]
    fn detects_conflict_messages() {
        use super::is_conflict_message;
        assert!(is_conflict_message("the winner is: path2"));
        assert!(is_conflict_message("a winner could not be determined."));
        assert!(!is_conflict_message("new or changed in both paths"));
        assert!(!is_conflict_message("copied (new)"));
        assert!(!is_conflict_message(
            "added file to list of potential conflicts to check: a.txt"
        ));
    }

    #[test]
    fn detects_unresolved_conflicts() {
        use super::is_unresolved_conflict;
        let suffixes = vec!["conflict".to_string()];
        assert!(is_unresolved_conflict(
            "moved (server-side) to: f1.txt.conflict1",
            &suffixes
        ));
        assert!(is_unresolved_conflict(
            "moved (server-side) to: f1.txt.conflict2",
            &suffixes
        ));
        assert!(!is_unresolved_conflict(
            "moved (server-side) to: f1.txt",
            &suffixes
        ));
        assert!(!is_unresolved_conflict("the winner is: path2", &suffixes));
    }

    #[test]
    fn hard_errors_are_not_transient() {
        assert!(!transient_error("permission denied"));
        assert!(!transient_error("quota exceeded"));
        assert!(!transient_error(
            "Failed to copy: failed to open source object: [403 - AccessDenied] Access denied"
        ));
    }
}
