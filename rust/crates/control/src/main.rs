//! Rust-порт CLI `yandex-rclone-control`.
//!
//! Drop-in по stdout-JSON для плазмоида и скриптов: те же команды и поля.

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use yandex_rclone_core::config::Config;
use yandex_rclone_core::paths;
use yandex_rclone_core::platform;
use yandex_rclone_core::skip;
use yandex_rclone_core::status::Status;

mod update;

const SERVICE: &str = "yandex-rclone-sync.service";
const PLASMOID: &str = "org.yandex.rclone";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = dispatch(&args);
    let ok = result.get("ok").and_then(Value::as_bool).unwrap_or(false);
    println!(
        "{}",
        serde_json::to_string(&result).unwrap_or_else(|_| "{\"ok\":false}".to_string())
    );
    std::process::exit(if ok { 0 } else { 1 });
}

fn dispatch(args: &[String]) -> Value {
    let Some(command) = args.first().map(String::as_str) else {
        return json!({"ok": false, "error": "нет команды"});
    };
    let result: Result<Value> = match command {
        "status" => cmd_status(args.get(1).map(String::as_str) == Some("--brief")),
        "get-config" => cmd_get_config(),
        "set-config" => cmd_set_config(args.get(1).map(String::as_str).unwrap_or("{}")),
        "set-config-bg" => cmd_set_config_bg(args.get(1).map(String::as_str).unwrap_or("{}")),
        "sync" => cmd_sync(),
        "pause" => cmd_pause(),
        "resume" => cmd_resume(),
        "start" => cmd_service("start"),
        "stop" => cmd_service("stop"),
        "restart" => cmd_service("restart"),
        "handoff" => cmd_handoff(),
        "watch-handoff" => cmd_watch_handoff(),
        "set-folder" => cmd_set_folder(
            args.get(1).map(String::as_str).unwrap_or(""),
            args.get(2).map(String::as_str).unwrap_or("on"),
        ),
        "folder-local-state" => {
            cmd_folder_local_state(args.get(1).map(String::as_str).unwrap_or(""))
        }
        "refresh-folders" => cmd_refresh_folders(),
        "cloud-folders" => cmd_cloud_folders(),
        "list-subfolders" => cmd_list_subfolders(args.get(1).map(String::as_str).unwrap_or("")),
        "resync" => cmd_resync(),
        "retry-skipped" => cmd_retry_skipped(),
        "clear-conflicts" => cmd_clear_conflicts(),
        "check-update" => update::cmd_check_update(&args[1..]),
        "update-status" => update::cmd_update_status(),
        "update" => update::cmd_update(&args[1..]),
        "update-worker" => update::cmd_update_worker(&args[1..]),
        "open-conflict" => cmd_open_conflict(
            args.get(1).map(String::as_str).unwrap_or(""),
            args.get(2).map(String::as_str).unwrap_or(""),
        ),
        "delete-conflict" => cmd_delete_conflict(
            args.get(1).map(String::as_str).unwrap_or(""),
            args.get(2).map(String::as_str).unwrap_or(""),
        ),
        "dismiss-conflict" => cmd_dismiss_conflict(
            args.get(1).map(String::as_str).unwrap_or(""),
            args.get(2).map(String::as_str).unwrap_or(""),
        ),
        "open-folder" => cmd_open_folder(),
        "open-log" => cmd_open_log(),
        "open-web" => cmd_open_web(),
        "settings" => cmd_settings(),
        "pick-folder" => cmd_pick_folder(args.get(1).map(String::as_str).unwrap_or("")),
        "autostart" => cmd_autostart(args.get(1).map(String::as_str).unwrap_or("on")),
        "autostart-bg" => cmd_autostart_bg(args.get(1).map(String::as_str).unwrap_or("on")),
        "link-menu" => cmd_link_menu(args.get(1).map(String::as_str).unwrap_or("status")),
        "add-to-panel" => cmd_add_to_panel(),
        "remove-from-panel" => cmd_remove_from_panel(),
        other => Ok(json!({"ok": false, "error": format!("неизвестная команда: {other}")})),
    };
    result.unwrap_or_else(|err| json!({"ok": false, "error": format!("{err:#}")}))
}

// ---------- status ----------

fn cmd_status(brief: bool) -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let status = Status::load(&paths::status_path());
    let active = service_active();
    let enabled = service_enabled();
    let paused = paths::flags_dir().join("pause").exists()
        || status
            .data
            .get("paused")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let mut state = status.get_str("state").unwrap_or_else(|| "idle".into());
    if !active {
        state = "stopped".into();
    } else if paused {
        state = "paused".into();
    }
    let state_text = state_text(&state);
    let detail = detail_text(&status, &state);
    let skipped = skipped_summary(&cfg);
    let cloud_folders = if brief {
        json!([])
    } else {
        status
            .data
            .get("cloudFolders")
            .cloned()
            .unwrap_or_else(|| read_json_value(&paths::cloud_cache(), json!([])))
    };
    let conflicts = status
        .data
        .get("conflicts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let conflicts_tail: Vec<Value> = conflicts
        .iter()
        .rev()
        .take(50)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let quota = status.data.get("quota").cloned().unwrap_or(json!({}));
    let folders = cfg.folders.clone();
    let local_root = cfg.local_root.clone();
    let interval = cfg.interval_seconds;
    let resolve = cfg.conflict_resolve.clone();
    let loser = cfg.conflict_loser.clone();
    let notify = cfg.notify.clone();
    let (update_available, update_latest) = update::status_flags();

    Ok(json!({
        "ok": true,
        "state": state,
        "stateText": state_text,
        "paused": paused,
        "active": active,
        "enabled": enabled,
        "folder": status.get_str("folder").unwrap_or_default(),
        "foldersDone": status.data.get("foldersDone").cloned().unwrap_or(Value::Null),
        "foldersTotal": status.data.get("foldersTotal").cloned().unwrap_or(Value::Null),
        "percent": status.data.get("percent").cloned().unwrap_or(Value::Null),
        "speed": status.data.get("speed").cloned().unwrap_or(Value::Null),
        "eta": status.data.get("eta").cloned().unwrap_or(Value::Null),
        "transfers": status.data.get("transfers").and_then(Value::as_i64).unwrap_or(0),
        "detail": detail,
        "lastOk": status.data.get("lastOk").cloned().unwrap_or(Value::Null),
        "lastError": status.data.get("lastError").cloned().unwrap_or(Value::Null),
        "lastAttempt": status.data.get("lastAttempt").cloned().unwrap_or(Value::Null),
        "cycleFinished": status.data.get("cycleFinished").cloned().unwrap_or(Value::Null),
        "conflictCount": status.data.get("conflictCount").and_then(Value::as_i64).unwrap_or(conflicts_tail.len() as i64),
        "conflicts": conflicts_tail,
        "skipped": skipped,
        "quota": quota,
        "folders": folders,
        "cloudFolders": cloud_folders,
        "localRoot": local_root,
        "intervalSeconds": interval,
        "conflictResolve": resolve,
        "conflictLoser": loser,
        "notify": notify,
        "updateAvailable": update_available,
        "updateLatest": update_latest,
        "rclone": rclone_version().unwrap_or_default(),
        "configPath": paths::config_path().to_string_lossy().to_string(),
        "logPath": paths::log_path().to_string_lossy().to_string(),
        "plasmoid": PLASMOID,
    }))
}

fn state_text(state: &str) -> &'static str {
    match state {
        "idle" => "Ожидание изменений",
        "syncing" => "Синхронизация",
        "paused" => "Пауза",
        "error" => "Ошибка",
        "offline" => "Нет связи",
        "stopped" => "Остановлено",
        "needs-resync" => "Нужен resync",
        "missing" => "Папка не найдена",
        _ => "Ожидание изменений",
    }
}

fn detail_text(status: &Status, state: &str) -> String {
    match state {
        "syncing" => {
            let folder = status.get_str("folder").unwrap_or_default();
            let done = status.data.get("foldersDone").and_then(Value::as_u64);
            let total = status.data.get("foldersTotal").and_then(Value::as_u64);
            let progress = match (done, total) {
                (Some(done), Some(total)) if total > 0 => format!(" ({done}/{total})"),
                _ => String::new(),
            };
            if folder.is_empty() {
                format!("обход файлов{progress}")
            } else {
                format!("обход файлов{progress} · {folder}")
            }
        }
        "error" => status
            .get_str("lastError")
            .unwrap_or_else(|| "ошибка".to_string()),
        "paused" => "синхронизация приостановлена".to_string(),
        "stopped" => "служба остановлена".to_string(),
        "offline" => "нет связи с облаком".to_string(),
        _ => "ожидание изменений".to_string(),
    }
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

fn read_json_value(path: &Path, default: Value) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(default)
}

fn service_active() -> bool {
    platform::service_control(&["is-active", SERVICE])
        .map(|result| result.active())
        .unwrap_or(false)
}

fn service_enabled() -> bool {
    platform::service_control(&["is-enabled", SERVICE])
        .map(|result| result.enabled())
        .unwrap_or(false)
}

// ---------- config ----------

fn cmd_get_config() -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let value = serde_json::to_value(&cfg)?;
    Ok(json!({
        "ok": true,
        "config": value,
        "serviceEnabled": service_enabled(),
        "rclone": rclone_version().unwrap_or_default(),
        "configPath": paths::config_path().to_string_lossy().to_string(),
        "logPath": paths::log_path().to_string_lossy().to_string(),
    }))
}

fn cmd_set_config(payload: &str) -> Result<Value> {
    let incoming: Value = serde_json::from_str(payload).context("некорректный JSON")?;
    let obj = incoming
        .as_object()
        .ok_or_else(|| anyhow!("ожидался объект"))?;
    let mut raw = read_raw_config();
    let old_remote = raw.get("remote").cloned();
    let old_root = raw.get("remoteRoot").cloned();
    for (key, value) in obj {
        raw.insert(key.clone(), value.clone());
    }
    normalize_raw_folders(&mut raw);
    normalize_raw_excludes(&mut raw);
    let remote_changed =
        raw.get("remote") != old_remote.as_ref() || raw.get("remoteRoot") != old_root.as_ref();
    write_json(&paths::config_path(), &Value::Object(raw))?;
    // Кэш папок облака привязан к remote/remoteRoot — при их смене сбрасываем.
    if remote_changed {
        let _ = fs::remove_file(paths::cloud_cache());
    }
    wake_daemon();
    Ok(json!({"ok": true}))
}

/// Запускает ту же команду отдельным процессом: окно настроек Plasma
/// закрывается и уничтожает QProcess, поэтому запись конфига должна пережить
/// закрытие диалога.
fn spawn_background(args: &[&str]) -> Result<Value> {
    let exe = platform::app_path("yandex-rclone-control");
    let ok = platform::spawn_detached(&exe, args);
    Ok(json!({"ok": ok}))
}

fn cmd_set_config_bg(payload: &str) -> Result<Value> {
    spawn_background(&["set-config", payload])
}

fn cmd_autostart_bg(mode: &str) -> Result<Value> {
    spawn_background(&["autostart", mode])
}

fn read_raw_config() -> Map<String, Value> {
    fs::read_to_string(paths::config_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn raw_folders(raw: &Map<String, Value>) -> Vec<String> {
    raw.get("folders")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn normalize_folders_vec(folders: &mut Vec<String>) {
    let mut set = BTreeSet::new();
    for folder in folders.iter() {
        let folder = folder.trim().trim_matches('/').to_string();
        if !folder.is_empty() {
            set.insert(folder);
        }
    }
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort_by_key(|folder| folder.matches('/').count());
    let mut result: Vec<String> = Vec::new();
    for folder in list {
        if !result
            .iter()
            .any(|parent| folder == *parent || folder.starts_with(&format!("{parent}/")))
        {
            result.push(folder);
        }
    }
    *folders = result;
}

fn normalize_raw_folders(raw: &mut Map<String, Value>) {
    let mut folders = raw_folders(raw);
    normalize_folders_vec(&mut folders);
    raw.insert("folders".to_string(), json!(folders));
}

fn normalize_raw_excludes(raw: &mut Map<String, Value>) {
    let excludes: Vec<String> = raw
        .get("excludes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .map(str::trim)
                .filter(|pattern| !pattern.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    raw.insert("excludes".to_string(), json!(excludes));
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    yandex_rclone_core::replace_file(&tmp, path)?;
    Ok(())
}

// ---------- folders ----------

fn cmd_set_folder(name: &str, mode: &str) -> Result<Value> {
    let name = name.trim().trim_matches('/');
    if name.is_empty() {
        return Ok(json!({"ok": false, "error": "не указано имя папки"}));
    }
    if !is_plain_relative_path(name) {
        return Ok(json!({"ok": false, "error": "недопустимый путь папки"}));
    }
    let cfg = Config::load(&paths::config_path());
    // Проверяем путь до изменения конфига: off-delete не должен удалять
    // что-либо за пределами localRoot из-за абсолютного имени или symlink.
    let delete_target = if mode == "off-delete" {
        match local_folder_path(&cfg, name) {
            Some(target) => Some(target),
            None => return Ok(json!({"ok": false, "error": "недопустимый путь папки"})),
        }
    } else {
        None
    };
    let mut raw = read_raw_config();
    let mut folders = raw_folders(&raw);
    folders.retain(|folder| folder != name);
    if mode == "on" {
        folders.push(name.to_string());
    }
    normalize_folders_vec(&mut folders);
    raw.insert("folders".to_string(), json!(folders));
    write_json(&paths::config_path(), &Value::Object(raw))?;

    let mut deleted = false;
    if let Some(target) = delete_target {
        if target.is_dir() && fs::remove_dir_all(&target).is_ok() {
            deleted = true;
        }
    }
    if mode != "on" {
        clear_folder_state(name);
    }
    let message = if deleted {
        format!("Папка «{name}» удалена локально и отключена от синхронизации.")
    } else {
        format!("Папка «{name}» отключена от синхронизации.")
    };
    platform::notify("Яндекс.Диск", &message);
    wake_daemon();
    Ok(json!({"ok": true, "folders": folders, "deleted": deleted}))
}

fn cmd_folder_local_state(name: &str) -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let Some(path) = local_folder_path(&cfg, name) else {
        return Ok(json!({"ok": false, "error": "недопустимый путь"}));
    };
    let exists = path.is_dir();
    let has_content = if exists {
        fs::read_dir(&path)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false)
    } else {
        false
    };
    Ok(json!({
        "ok": true,
        "exists": exists,
        "hasContent": has_content,
        "path": path.to_string_lossy().to_string(),
    }))
}

fn is_plain_relative_path(value: &str) -> bool {
    let path = Path::new(value);
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn local_folder_path(cfg: &Config, name: &str) -> Option<PathBuf> {
    let root = cfg.local_root_path();
    let name = name.trim_matches('/');
    if name.is_empty() || !is_plain_relative_path(name) {
        return None;
    }
    let target = root.join(name);
    if target == root {
        return None;
    }
    // Если папка уже существует, symlink в её пути не должен выводить
    // удаление/открытие за пределы localRoot.
    if target.exists() {
        let root_canon = root.canonicalize().ok()?;
        let target_canon = target.canonicalize().ok()?;
        if !target_canon.starts_with(&root_canon) {
            return None;
        }
    }
    Some(target)
}

fn clear_folder_state(name: &str) {
    let slug = slugify(name);
    let _ = fs::remove_dir_all(paths::bisync_dir().join(&slug));
    for suffix in [".done", ".hold"] {
        let _ = fs::remove_file(paths::first_run_dir().join(format!("{slug}{suffix}")));
    }
}

fn cmd_cloud_folders() -> Result<Value> {
    let folders: Vec<String> = fs::read_to_string(paths::cloud_cache())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_array().cloned())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "ok": true,
        "cached": !folders.is_empty(),
        "folders": folders,
    }))
}

fn cmd_refresh_folders() -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let mut args: Vec<String> = vec![
        "lsf".into(),
        cfg.remote_path(""),
        "--dirs-only".into(),
        "--recursive".into(),
        "--max-depth".into(),
        "6".into(),
    ];
    for pattern in &cfg.excludes {
        args.push("--exclude".into());
        args.push(pattern.clone());
    }
    // Полный обход большого облака с max-depth 6 может идти дольше 5 минут
    // (на реальном диске ~6 минут). 900 с оставляют запас и не вешают UI.
    let output = run_rclone(&args, 900)?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err
            .lines()
            .last()
            .unwrap_or("нет связи с облаком")
            .to_string();
        return Ok(json!({"ok": false, "error": last, "folders": []}));
    }
    let mut folders: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.trim_end_matches('/').to_string())
        .collect();
    folders.sort();
    folders.dedup();
    write_json(&paths::cloud_cache(), &json!(folders))?;
    Ok(json!({"ok": true, "folders": folders}))
}

fn cmd_list_subfolders(path: &str) -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let mut args: Vec<String> = vec![
        "lsf".into(),
        cfg.remote_path(path),
        "--dirs-only".into(),
        "--max-depth".into(),
        "1".into(),
    ];
    for pattern in &cfg.excludes {
        args.push("--exclude".into());
        args.push(pattern.clone());
    }
    let output = run_rclone(&args, 60)?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err
            .lines()
            .last()
            .unwrap_or("нет связи с облаком")
            .to_string();
        return Ok(json!({"ok": false, "error": last, "folders": []}));
    }
    let folders: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.trim_end_matches('/').to_string())
        .collect();
    Ok(json!({"ok": true, "folders": folders}))
}

// ---------- действия ----------

fn wake_daemon() {
    let _ = fs::create_dir_all(paths::flags_dir());
    let _ = fs::write(paths::flags_dir().join("now"), "1");
    if !service_active() {
        let _ = platform::service_control(&["start", SERVICE]);
    }
}

fn cmd_sync() -> Result<Value> {
    wake_daemon();
    Ok(json!({"ok": true}))
}

fn cmd_pause() -> Result<Value> {
    let _ = fs::create_dir_all(paths::flags_dir());
    let _ = fs::write(paths::flags_dir().join("pause"), "1");
    Ok(json!({"ok": true}))
}

fn cmd_resume() -> Result<Value> {
    let _ = fs::remove_file(paths::flags_dir().join("pause"));
    wake_daemon();
    Ok(json!({"ok": true}))
}

fn cmd_service(action: &str) -> Result<Value> {
    let ok = platform::service_control(&[action, SERVICE])
        .map(|result| result.success)
        .unwrap_or(false);
    Ok(json!({"ok": ok}))
}

fn cmd_resync() -> Result<Value> {
    let _ = fs::create_dir_all(paths::flags_dir());
    let _ = fs::write(paths::flags_dir().join("resync"), "\"all\"");
    let _ = fs::remove_file(paths::flags_dir().join("pause"));
    let _ = fs::remove_file(paths::flags_dir().join("now"));
    let _ = platform::service_control(&["start", SERVICE]);
    let _ = fs::write(paths::flags_dir().join("now"), "1");
    platform::notify(
        "Яндекс.Диск",
        "Запущена полная пересинхронизация всех папок.",
    );
    Ok(json!({"ok": true}))
}

/// Проверяет папку/относительный путь и возвращает (путь к файлу, каталог).
fn conflict_target(cfg: &Config, folder: &str, relative: &str) -> Option<(PathBuf, PathBuf)> {
    if folder.is_empty() || relative.is_empty() {
        return None;
    }
    if !cfg.folders.iter().any(|item| item == folder) {
        return None;
    }
    if !is_plain_relative_path(relative) {
        return None;
    }
    let base = cfg.local_root_path().join(folder).join(relative);
    let parent = base.parent()?.to_path_buf();
    if parent.exists() {
        let folder_root = cfg.local_root_path().join(folder);
        let root_canon = folder_root.canonicalize().ok()?;
        let parent_canon = parent.canonicalize().ok()?;
        if !parent_canon.starts_with(&root_canon) {
            return None;
        }
    }
    Some((base, parent))
}

fn cmd_open_conflict(folder: &str, relative: &str) -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let Some((_, parent)) = conflict_target(&cfg, folder, relative) else {
        return Ok(json!({"ok": false, "error": "недопустимый путь конфликта"}));
    };
    let target = if parent.exists() {
        parent
    } else {
        cfg.local_root_path().join(folder)
    };
    Ok(json!({"ok": platform::open_path(&target)}))
}

fn cmd_delete_conflict(folder: &str, relative: &str) -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let Some((base, parent)) = conflict_target(&cfg, folder, relative) else {
        return Ok(json!({"ok": false, "error": "недопустимый путь конфликта"}));
    };
    let name = base
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if name.is_empty() {
        return Ok(json!({"ok": false, "error": "не удалось определить имя файла"}));
    }
    // Суффикс берём из конфига: пользователь может изменить его в настройках.
    let mut suffixes: Vec<String> = cfg
        .conflict_suffix
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    if suffixes.is_empty() {
        suffixes.push("conflict".to_string());
    }
    let prefixes: Vec<String> = suffixes
        .iter()
        .map(|suffix| format!("{name}.{suffix}"))
        .collect();
    let mut deleted: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(&parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(candidate) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            let Some(rest) = prefixes
                .iter()
                .find_map(|prefix| candidate.strip_prefix(prefix))
            else {
                continue;
            };
            if rest.is_empty() || !rest.chars().all(|ch| ch.is_ascii_digit()) || !path.is_file() {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                deleted.push(candidate.to_string());
            } else {
                failed.push(candidate.to_string());
            }
        }
    }
    if !failed.is_empty() {
        // Часть копий удалить не удалось — не скрываем конфликт, иначе
        // оставшиеся файлы потеряются из виду.
        return Ok(json!({
            "ok": false,
            "error": "не удалось удалить часть копий конфликта",
            "deleted": deleted,
            "failed": failed,
        }));
    }
    if deleted.is_empty() {
        // Ничего не нашли. При политике delete проигравшую копию уже удалил
        // rclone, поэтому запись можно убрать. В остальных режимах не
        // скрываем конфликт: возможно, изменён суффикс.
        if cfg.conflict_loser == "delete" {
            let _ = queue_dismiss_conflict(folder, relative);
            let mut status = Status::load(&paths::status_path());
            remove_conflict_entries(&mut status, folder, relative);
            status.save()?;
            return Ok(json!({
                "ok": true,
                "deleted": [],
                "note": "проигравшая копия уже удалена",
            }));
        }
        return Ok(json!({
            "ok": false,
            "error": "файлы конфликта не найдены — возможно, изменён суффикс",
            "deleted": [],
        }));
    }
    let _ = queue_dismiss_conflict(folder, relative);
    let mut status = Status::load(&paths::status_path());
    remove_conflict_entries(&mut status, folder, relative);
    status.save()?;
    Ok(json!({"ok": true, "deleted": deleted}))
}

fn cmd_dismiss_conflict(folder: &str, relative: &str) -> Result<Value> {
    queue_dismiss_conflict(folder, relative)?;
    let mut status = Status::load(&paths::status_path());
    remove_conflict_entries(&mut status, folder, relative);
    status.save()?;
    Ok(json!({"ok": true}))
}

fn remove_conflict_entries(status: &mut Status, folder: &str, relative: &str) {
    let mut list = status
        .data
        .get("conflicts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    list.retain(|entry| {
        let entry_folder = entry.get("folder").and_then(Value::as_str).unwrap_or("");
        let entry_path = entry.get("path").and_then(Value::as_str).unwrap_or("");
        !(entry_folder == folder && entry_path == relative)
    });
    status.set("conflictCount", json!(list.len()));
    status.set("conflicts", Value::Array(list));
}

/// Ставит ключ в очередь на удаление из состояния демона (он держит список
/// конфликтов в памяти и иначе перезапишет status.json).
fn queue_dismiss_conflict(folder: &str, relative: &str) -> Result<()> {
    let path = paths::flags_dir().join("dismiss-conflicts");
    let mut keys: Vec<Value> = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let key = json!([folder, relative]);
    if !keys.iter().any(|item| item == &key) {
        keys.push(key);
    }
    fs::create_dir_all(paths::flags_dir())?;
    fs::write(&path, Value::Array(keys).to_string())?;
    Ok(())
}

fn cmd_clear_conflicts() -> Result<Value> {
    // Демон держит статус в памяти, поэтому одного изменения status.json
    // недостаточно: ставим флаг, который он увидит при следующем сохранении.
    let _ = fs::create_dir_all(paths::flags_dir());
    let _ = fs::write(paths::flags_dir().join("clear-conflicts"), "1");
    let mut status = Status::load(&paths::status_path());
    status.set("conflicts", json!([]));
    status.set("conflictCount", json!(0));
    status.save()?;
    Ok(json!({"ok": true}))
}

fn cmd_retry_skipped() -> Result<Value> {
    // Демон держит skip.json и может перезаписать его своим сохранением,
    // поэтому просим его сбросить список флагом. Если демон не запущен,
    // чистим файл сразу.
    let flag = paths::flags_dir().join("retry-skipped");
    fs::create_dir_all(paths::flags_dir())?;
    fs::write(&flag, "1")?;
    if !service_active() {
        let _ = fs::remove_file(paths::skip_path());
    }
    wake_daemon();
    platform::notify(
        "Яндекс.Диск",
        "Список пропущенных очищен, файлы будут проверены заново.",
    );
    Ok(json!({"ok": true}))
}

fn cmd_open_folder() -> Result<Value> {
    let cfg = Config::load(&paths::config_path());
    let root = cfg.local_root_path();
    let _ = fs::create_dir_all(&root);
    Ok(json!({"ok": platform::open_path(&root)}))
}

fn cmd_open_log() -> Result<Value> {
    Ok(json!({"ok": platform::open_path(&paths::log_path())}))
}

fn cmd_open_web() -> Result<Value> {
    Ok(json!({"ok": platform::open_url("https://disk.yandex.ru")}))
}

fn cmd_settings() -> Result<Value> {
    // На Windows конфигуратор установлен как YandexDiskConfigurator.exe,
    // на macOS — yandex-rclone-installer-gui; оба открывают панель управления.
    if cfg!(windows) || cfg!(target_os = "macos") {
        let exe = if cfg!(windows) {
            let exe = platform::app_path("YandexDiskConfigurator");
            if exe.exists() {
                exe
            } else {
                paths::install_dir().join("YandexDiskConfigurator.exe")
            }
        } else {
            platform::app_path("yandex-rclone-installer-gui")
        };
        if exe.exists() {
            let ok = platform::spawn_detached(&exe, &["--panel", "--tab", "settings"]);
            return Ok(json!({"ok": ok, "gui": true}));
        }
    }
    // В KDE настройки живут в плазмоиде, но пункт меню приложений и старый
    // диалог должны открывать конфигуратор. В Linux-сборке это
    // yandex-rclone-installer-gui в режиме Configure.
    let exe = platform::app_path("yandex-rclone-installer-gui");
    if exe.exists() {
        std::env::set_var("YANDEX_RCLONE_GUI_MODE", "configure");
        let ok = platform::spawn_detached(&exe, &[]);
        return Ok(json!({"ok": ok, "gui": true}));
    }
    Ok(json!({"ok": platform::open_path(&paths::config_dir()), "gui": false}))
}

fn cmd_autostart(mode: &str) -> Result<Value> {
    let enabled = mode == "on";
    if cfg!(windows) {
        let sync = platform::app_path("yandex-rclone-sync");
        let ok = platform::autostart(&sync, enabled).is_ok();
        return Ok(json!({"ok": ok, "enabled": enabled}));
    }
    let action = if enabled { "enable" } else { "disable" };
    let ok = platform::service_control(&[action, SERVICE])
        .map(|result| result.success)
        .unwrap_or(false);
    Ok(json!({"ok": ok, "enabled": enabled}))
}

fn cmd_link_menu(mode: &str) -> Result<Value> {
    if cfg!(windows) {
        let menu = platform::app_path("yandex-rclone-menu");
        return match mode {
            "status" => Ok(json!({"ok": true, "enabled": platform::context_menu_status()})),
            "on" | "off" => {
                let enabled = mode == "on";
                match platform::context_menu(&menu, enabled) {
                    Ok(()) => Ok(json!({"ok": true, "enabled": enabled})),
                    Err(err) => Ok(json!({"ok": false, "error": err})),
                }
            }
            other => Ok(json!({"ok": false, "error": format!("неизвестный режим: {other}")})),
        };
    }
    if cfg!(target_os = "macos") {
        let menu = platform::app_path("yandex-rclone-menu");
        return match mode {
            "status" => Ok(json!({
                "ok": true,
                "enabled": platform::finder_quick_action_status()
            })),
            "on" | "off" => {
                let enabled = mode == "on";
                match platform::finder_quick_action(enabled, &menu) {
                    Ok(()) => Ok(json!({"ok": true, "enabled": enabled})),
                    Err(err) => Ok(json!({"ok": false, "error": err})),
                }
            }
            other => Ok(json!({"ok": false, "error": format!("неизвестный режим: {other}")})),
        };
    }
    let dest = paths::home().join(".local/share/kio/servicemenus/yandex-rclone-link.desktop");
    let source =
        paths::home().join(".local/share/yandex-rclone/servicemenus/yandex-rclone-link.desktop");
    match mode {
        "status" => Ok(json!({"ok": true, "enabled": dest.exists()})),
        "on" => {
            if !source.exists() {
                return Ok(json!({"ok": false, "error": "нет исходного servicemenu"}));
            }
            if let Some(parent) = dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            fs::copy(&source, &dest)?;
            // В kio/servicemenus KDE запускает .desktop только с битом x,
            // иначе KIO сообщает «У вас нет доступа для запуска этого файла».
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = fs::metadata(&dest) {
                    let mut permissions = meta.permissions();
                    permissions.set_mode(0o755);
                    let _ = fs::set_permissions(&dest, permissions);
                }
            }
            let _ = Command::new("kbuildsycoca6").status();
            Ok(json!({"ok": true, "enabled": true}))
        }
        "off" => {
            let _ = fs::remove_file(&dest);
            let _ = Command::new("kbuildsycoca6").status();
            Ok(json!({"ok": true, "enabled": false}))
        }
        other => Ok(json!({"ok": false, "error": format!("неизвестный режим: {other}")})),
    }
}

fn cmd_pick_folder(start: &str) -> Result<Value> {
    match platform::pick_folder("Локальная папка синхронизации", start) {
        Some(path) => Ok(json!({"ok": true, "path": path})),
        None => Ok(json!({"ok": false, "error": "диалог выбора папки отменён"})),
    }
}

fn cmd_handoff() -> Result<Value> {
    let marker = paths::flags_dir().join("handoff");
    // Маркер живёт, пока работает watcher. Просроченный (после падения
    // watcher) не должен блокировать новые передачи.
    if let Ok(meta) = fs::metadata(&marker) {
        if let Ok(modified) = meta.modified() {
            if modified
                .elapsed()
                .map(|age| age.as_secs() < 3600)
                .unwrap_or(false)
            {
                return Ok(json!({"ok": true, "already": true}));
            }
        }
        let _ = fs::remove_file(&marker);
    }
    let _ = fs::create_dir_all(paths::flags_dir());
    let _ = fs::write(&marker, "1");

    let paused = paths::flags_dir().join("pause").exists();
    let _ = fs::remove_file(paths::flags_dir().join("pause"));
    wake_daemon();

    let body = if paused {
        "Пауза снята. Синхронизирую изменения — дождитесь уведомления о завершении."
    } else {
        "Синхронизирую изменения — дождитесь уведомления о завершении."
    };
    platform::notify("Яндекс.Диск", body);

    let exe = platform::app_path("yandex-rclone-control");
    if !platform::spawn_detached(&exe, &["watch-handoff"]) {
        let _ = fs::remove_file(&marker);
        return Ok(json!({"ok": false, "error": "не удалось запустить watcher"}));
    }
    Ok(json!({"ok": true}))
}

fn cmd_watch_handoff() -> Result<Value> {
    // Один watcher на передачу.
    let lock_path = paths::state_dir().join("handoff.watch.lock");
    let mut lock = platform::FileLock::new();
    if !lock.acquire(&lock_path).map_err(|err| anyhow!(err))? {
        return Ok(json!({"ok": false, "error": "already running"}));
    }

    let marker = paths::flags_dir().join("handoff");
    let started = Instant::now();
    // baseline — завершение цикла, которое было до принятия запроса.
    // Нельзя брать cycleFinished на момент старта: если проход уже шёл,
    // его завершение не должно считаться окончанием передачи.
    let mut baseline: Option<String> = None;
    let mut done_ok = false;
    while started.elapsed() < Duration::from_secs(3600) {
        std::thread::sleep(Duration::from_secs(3));
        let status = Status::load(&paths::status_path());
        let state = status.get_str("state").unwrap_or_default();
        let finished = status.get_str("cycleFinished");
        if paths::flags_dir().join("now").exists() {
            // Запрос ещё не принят демоном — ждём.
            baseline = None;
        } else if baseline.is_none() && finished.is_some() {
            baseline = finished;
        } else if let (Some(base), Some(done)) = (&baseline, &finished) {
            if done != base && state != "syncing" {
                done_ok = true;
                if state == "error" || state == "offline" {
                    platform::notify(
                        "Яндекс.Диск: передача",
                        "Синхронизация завершилась с ошибкой — проверьте журнал.",
                    );
                } else {
                    platform::notify(
                        "Яндекс.Диск",
                        "Все изменения в облаке. Можно переключаться на другой ПК.",
                    );
                }
                break;
            }
        }
    }
    let _ = fs::remove_file(&marker);
    if !done_ok {
        platform::notify(
            "Яндекс.Диск",
            "Передача не завершилась за час. Проверьте статус.",
        );
        return Ok(json!({"ok": false, "error": "timeout"}));
    }
    Ok(json!({"ok": true}))
}

fn cmd_add_to_panel() -> Result<Value> {
    if cfg!(windows) {
        return Ok(json!({"ok": true, "output": "нет панели Plasma на Windows"}));
    }
    let script = "var added = 0; var exists = 0; \
for (var i = 0; i < panelIds.length; i++) { var p = panelById(panelIds[i]); if (!p) continue; \
for (var j = 0; j < p.widgetIds.length; j++) { var w = p.widgetById(p.widgetIds[j]); \
if (w && w.type === '__ID__') { exists++; } } } \
if (exists === 0) { for (var k = 0; k < panelIds.length; k++) { var q = panelById(panelIds[k]); \
if (!q) continue; var nw = q.addWidget('__ID__'); if (nw) { added++; break; } } } \
print('added=' + added + ' exists=' + exists);"
        .replace("__ID__", PLASMOID);
    let output = plasma_script(&script);
    Ok(json!({"ok": output.is_some(), "output": output}))
}

fn cmd_remove_from_panel() -> Result<Value> {
    if cfg!(windows) {
        return Ok(json!({"ok": true, "output": "нет панели Plasma на Windows"}));
    }
    let script = "var removed = 0; \
for (var i = 0; i < panelIds.length; i++) { var p = panelById(panelIds[i]); if (!p) continue; \
var ids = p.widgetIds.slice(); \
for (var j = 0; j < ids.length; j++) { var w = p.widgetById(ids[j]); \
if (w && w.type === '__ID__') { w.remove(); removed++; } } } \
print('removed=' + removed);"
        .replace("__ID__", PLASMOID);
    let output = plasma_script(&script);
    Ok(json!({"ok": output.is_some(), "output": output}))
}

fn plasma_script(script: &str) -> Option<String> {
    let output = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.kde.plasmashell",
            "/PlasmaShell",
            "org.kde.PlasmaShell",
            "evaluateScript",
            "s",
            script,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

// ---------- helpers ----------

fn rclone_path() -> String {
    platform::rclone_path()
}

fn rclone_version() -> Option<String> {
    let mut command = Command::new(rclone_path());
    command.arg("version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(ToString::to_string)
}

fn run_rclone(args: &[String], timeout_secs: u64) -> Result<Output> {
    #[cfg(target_os = "linux")]
    {
        return Command::new("timeout")
            .arg(format!("{timeout_secs}s"))
            .arg(rclone_path())
            .args(args)
            .output()
            .context("не удалось запустить rclone");
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = timeout_secs;
        let mut command = Command::new(rclone_path());
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command.output().context("не удалось запустить rclone")
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "yandex-rclone-control-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn test_config(root: &Path) -> Config {
        Config {
            local_root: root.to_string_lossy().into_owned(),
            folders: vec!["Docs".to_string()],
            ..Config::default()
        }
    }

    #[test]
    fn folder_path_rejects_escape_components() {
        let root = temp_root("paths");
        let cfg = test_config(&root);
        assert_eq!(local_folder_path(&cfg, "Docs"), Some(root.join("Docs")));
        assert_eq!(
            local_folder_path(&cfg, "Docs/sub"),
            Some(root.join("Docs").join("sub"))
        );
        assert!(local_folder_path(&cfg, "../escape").is_none());
        assert!(local_folder_path(&cfg, "Docs/../../escape").is_none());
        assert!(local_folder_path(&cfg, "./Docs").is_none());
        assert!(local_folder_path(&cfg, "").is_none());
        assert!(conflict_target(&cfg, "Docs", "../secret").is_none());
        assert!(conflict_target(&cfg, "Docs", "a/b.txt").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn folder_path_rejects_symlink_escape() {
        let root = temp_root("root");
        let outside = temp_root("outside");
        std::fs::create_dir_all(outside.join("secret")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let cfg = test_config(&root);
        assert!(local_folder_path(&cfg, "link/secret").is_none());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[cfg(windows)]
    #[test]
    fn folder_path_rejects_windows_prefix() {
        let root = temp_root("winpaths");
        let cfg = test_config(&root);
        assert!(local_folder_path(&cfg, r"C:\Windows").is_none());
        assert!(local_folder_path(&cfg, r"\Windows").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
