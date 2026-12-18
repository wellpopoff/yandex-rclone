//! Проверка и установка обновлений yandex-rclone через GitHub Releases.
//!
//! Проверка — по API GitHub через `curl` (без новых сетевых зависимостей),
//! установка — отдельным фоновым процессом `control update-worker`, который
//! скачивает `.run`, сверяет SHA-256 и версию и запускает установщик в режиме
//! `--stage update` (с полным сохранением config.json и состояния).

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use yandex_rclone_core::config::Config;
use yandex_rclone_core::now_iso;
use yandex_rclone_core::paths;
use yandex_rclone_core::platform;

const API_LATEST: &str = "https://api.github.com/repos/wellpopoff/yandex-rclone/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/wellpopoff/yandex-rclone/releases/download/";
const CHECK_INTERVAL_SECS: u64 = 24 * 3600;
const USER_AGENT: &str = "yandex-rclone";

/// Скрывает консольное окно дочерней программы на Windows.
#[cfg_attr(not(windows), allow(unused_variables))]
fn hidden(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_state() -> Map<String, Value> {
    fs::read_to_string(paths::update_state())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn write_state(state: &Map<String, Value>) -> Result<()> {
    let path = paths::update_state();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(state.clone()))?;
    text.push('\n');
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    yandex_rclone_core::replace_file(&tmp, &path)?;
    Ok(())
}

fn current_version() -> String {
    fs::read_to_string(paths::installed_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value
                .get("version")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// Парсит `X.Y.Z` (допускается ведущая `v` и суффикс после `-`).
pub fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let text = raw.trim().trim_start_matches('v');
    let core = text.split(['-', '+']).next().unwrap_or(text);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn valid_version(version: &str) -> bool {
    parse_version(version).is_some() && version.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
}

fn asset_name_for(version: &str) -> String {
    if cfg!(windows) {
        format!("YandexDiskRclone-Setup-{version}.exe")
    } else {
        format!("yandex-rclone-install-rust-{version}.run")
    }
}

fn expected_asset_url(tag: &str, asset_name: &str) -> String {
    format!("{DOWNLOAD_PREFIX}{tag}/{asset_name}")
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        fs::File::open(path).with_context(|| format!("не открыть {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn curl_text(url: &str, timeout_secs: u64) -> Result<String> {
    let timeout = timeout_secs.to_string();
    let mut command = Command::new("curl");
    command.args([
        "-fsSL",
        "--connect-timeout",
        "10",
        "--max-time",
        &timeout,
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        &format!("User-Agent: {USER_AGENT}"),
        url,
    ]);
    hidden(&mut command);
    let output = command
        .output()
        .context("не удалось запустить curl (установлен ли он?)")?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err.lines().last().unwrap_or("ошибка сети").trim();
        bail!("не удалось запросить {url}: {last}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn hex_token_from_line(line: &str) -> Option<String> {
    for token in line.split_whitespace() {
        let token = token.trim_start_matches('*');
        if is_sha256(token) {
            return Some(token.to_ascii_lowercase());
        }
    }
    None
}

fn parse_checksum_file(text: &str, asset_name: &str) -> Option<String> {
    let mut fallback = None;
    for raw_line in text.lines() {
        let line = raw_line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        let Some(hash) = hex_token_from_line(line) else {
            continue;
        };
        if line.contains(asset_name) {
            return Some(hash);
        }
        if fallback.is_none() {
            fallback = Some(hash);
        }
    }
    fallback
}

fn parse_sha_from_notes(notes: &str) -> Option<String> {
    for line in notes.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("sha-256") && !lower.contains("sha256") {
            continue;
        }
        let bytes = line.as_bytes();
        let mut start = None;
        for (idx, ch) in line.char_indices() {
            if ch.is_ascii_hexdigit() {
                if start.is_none() {
                    start = Some(idx);
                }
            } else if let Some(s) = start.take() {
                if idx - s == 64 && is_sha256(&line[s..idx]) {
                    return Some(line[s..idx].to_ascii_lowercase());
                }
            }
        }
        if let Some(s) = start {
            if bytes.len() - s == 64 && is_sha256(&line[s..]) {
                return Some(line[s..].to_ascii_lowercase());
            }
        }
    }
    None
}

fn fetch_release_checksum(
    assets: &[Value],
    tag: &str,
    run_name: &str,
    notes: &str,
) -> Option<String> {
    let mut candidates: Vec<&str> = Vec::new();
    for asset in assets {
        if let Some(name) = asset.get("name").and_then(Value::as_str) {
            if name == format!("{run_name}.sha256") || name == "SHA256SUMS" {
                if let Some(url) = asset.get("browser_download_url").and_then(Value::as_str) {
                    if url == expected_asset_url(tag, name) {
                        candidates.push(url);
                    }
                }
            }
        }
    }
    // Предпочитаем персональный .sha256, затем SHA256SUMS.
    candidates.sort_by_key(|url| if url.ends_with("SHA256SUMS") { 1 } else { 0 });
    for url in candidates {
        if let Ok(text) = curl_text(url, 20) {
            if let Some(hash) = parse_checksum_file(&text, run_name) {
                return Some(hash);
            }
        }
    }
    parse_sha_from_notes(notes)
}

fn output_tail(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let text = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(4)..].join(" | ");
    if tail.chars().count() > 400 {
        tail.chars().take(400).collect()
    } else {
        tail
    }
}

#[cfg(not(windows))]
fn run_with_timeout(program: &str, args: &[&str], timeout_secs: u64) -> Result<Output> {
    #[cfg(target_os = "linux")]
    {
        Command::new("timeout")
            .arg(timeout_secs.to_string())
            .arg(program)
            .args(args)
            .output()
            .with_context(|| format!("не удалось запустить {program}"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = timeout_secs;
        Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("не удалось запустить {program}"))
    }
}

fn lock_is_free() -> bool {
    let mut lock = platform::FileLock::new();
    match lock.acquire(&paths::update_lock()) {
        Ok(true) => {
            lock.release();
            true
        }
        _ => false,
    }
}

fn worker_busy_state(state: &Map<String, Value>) -> bool {
    matches!(
        state.get("status").and_then(Value::as_str),
        Some("starting") | Some("downloading") | Some("verifying") | Some("installing")
    )
}

fn set_worker_status(state: &mut Map<String, Value>, status: &str, message: &str) -> Result<()> {
    state.insert("status".into(), json!(status));
    state.insert("message".into(), json!(message));
    state.insert("updatedAt".into(), json!(now_iso()));
    write_state(state)
}

// ---------- check-update ----------

pub fn cmd_check_update(args: &[String]) -> Result<Value> {
    let force = args.iter().any(|a| a == "--force");
    let if_due = args.iter().any(|a| a == "--if-due");
    let auto = args.iter().any(|a| a == "--auto");
    let cfg = Config::load(&paths::config_path());
    if auto && !cfg.update_auto_check {
        return Ok(json!({"ok": true, "skipped": "disabled", "available": false}));
    }

    let current = current_version();
    let old_state = read_state();
    if worker_busy_state(&old_state) || !lock_is_free() {
        return Ok(json!({
            "ok": true,
            "skipped": "busy",
            "current": current,
            "latest": old_state.get("latest").cloned().unwrap_or(Value::Null),
            "available": false,
        }));
    }
    if if_due && !force && old_state.get("ok").and_then(Value::as_bool) == Some(true) {
        let checked = old_state
            .get("checkedEpoch")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let same_current =
            old_state.get("current").and_then(Value::as_str) == Some(current.as_str());
        if same_current && now_secs().saturating_sub(checked) < CHECK_INTERVAL_SECS {
            return Ok(json!({
                "ok": true,
                "cached": true,
                "current": current,
                "latest": old_state.get("latest").cloned().unwrap_or(Value::Null),
                "available": old_state.get("available").and_then(Value::as_bool).unwrap_or(false),
                "state": Value::Object(old_state),
            }));
        }
    }

    let fetched = (|| -> Result<Map<String, Value>> {
        let text = curl_text(API_LATEST, 20)?;
        let release: Value =
            serde_json::from_str(&text).context("некорректный ответ GitHub API")?;
        let tag = release
            .get("tag_name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("в ответе GitHub нет tag_name"))?
            .trim()
            .to_string();
        let latest = tag.trim_start_matches('v').to_string();
        if !valid_version(&latest) {
            bail!("некорректная версия релиза: {latest}");
        }
        if tag != latest && tag != format!("v{latest}") {
            bail!("неожиданный тег релиза: {tag}");
        }
        let release_tag = if tag.starts_with('v') {
            tag.as_str()
        } else {
            ""
        };
        let run_name = asset_name_for(&latest);
        let assets = release
            .get("assets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut asset_url = None;
        let mut asset_size = None;
        for asset in &assets {
            if asset.get("name").and_then(Value::as_str) == Some(run_name.as_str()) {
                asset_url = asset
                    .get("browser_download_url")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                asset_size = asset.get("size").and_then(Value::as_i64);
            }
        }
        // GitHub-тег у нас всегда с 'v'; если API вернул без него — URL всё равно
        // проверяем по фактическому тегу из ответа.
        let available = is_newer(&latest, &current);
        let tag_for_url = if release_tag.is_empty() {
            tag.as_str()
        } else {
            release_tag
        };
        let expected_url = expected_asset_url(tag_for_url, &run_name);
        let asset_url = match asset_url {
            Some(url) => {
                if url != expected_url {
                    bail!("неожиданная ссылка на ассет: {url}");
                }
                url
            }
            // Установленная версия уже не старее последнего релиза: ассет
            // обновления не нужен (например, Windows-релиз ещё не опубликован).
            None if !available => String::new(),
            None => bail!("в релизе {tag} нет {run_name}"),
        };
        let notes = release
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let sha256 = if asset_url.is_empty() {
            None
        } else {
            fetch_release_checksum(&assets, tag_for_url, &run_name, &notes)
        };

        let mut state = Map::new();
        state.insert("ok".into(), json!(true));
        state.insert("checkedAt".into(), json!(now_iso()));
        state.insert("checkedEpoch".into(), json!(now_secs()));
        state.insert("current".into(), json!(current));
        state.insert("latest".into(), json!(latest));
        state.insert("available".into(), json!(available));
        state.insert(
            "name".into(),
            release.get("name").cloned().unwrap_or(Value::Null),
        );
        state.insert("notes".into(), json!(notes));
        state.insert(
            "htmlUrl".into(),
            release.get("html_url").cloned().unwrap_or(Value::Null),
        );
        state.insert(
            "publishedAt".into(),
            release.get("published_at").cloned().unwrap_or(Value::Null),
        );
        state.insert("tag".into(), json!(tag_for_url));
        state.insert("assetName".into(), json!(run_name));
        state.insert("assetUrl".into(), json!(asset_url));
        state.insert("assetSize".into(), json!(asset_size.unwrap_or(0)));
        state.insert(
            "sha256".into(),
            sha256.map(Value::String).unwrap_or(Value::Null),
        );
        state.insert("error".into(), Value::Null);
        state.insert("status".into(), json!("idle"));
        state.insert("message".into(), json!(""));
        state.insert("updatedAt".into(), json!(now_iso()));
        let mut notified = old_state
            .get("notifiedVersion")
            .cloned()
            .unwrap_or(Value::Null);
        if auto && available {
            let already = notified.as_str() == Some(latest.as_str());
            if !already {
                platform::notify(
                    "Яндекс.Диск: доступно обновление",
                    &format!("Вышла версия {latest}. Откройте виджет, чтобы установить."),
                );
                notified = json!(latest);
            }
        }
        state.insert("notifiedVersion".into(), notified);
        Ok(state)
    })();

    match fetched {
        Ok(state) => {
            write_state(&state)?;
            Ok(Value::Object(state))
        }
        Err(err) => {
            if auto {
                Ok(
                    json!({"ok": true, "skipped": "error", "silent": true, "error": format!("{err:#}")}),
                )
            } else {
                Ok(json!({
                    "ok": false,
                    "error": format!("{err:#}"),
                    "current": current,
                }))
            }
        }
    }
}

// ---------- update-status ----------

fn effective_state(state: &Map<String, Value>) -> Value {
    let current = current_version();
    let latest = state
        .get("latest")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let available = state
        .get("available")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && is_newer(&latest, &current);
    let mut map = state.clone();
    map.insert("ok".into(), json!(true));
    map.insert("current".into(), json!(current));
    map.insert("available".into(), json!(available));
    map.insert(
        "busy".into(),
        json!(worker_busy_state(state) || !lock_is_free()),
    );
    Value::Object(map)
}

pub fn cmd_update_status() -> Result<Value> {
    let state = read_state();
    Ok(effective_state(&state))
}

/// Короткие поля для `control status`.
pub fn status_flags() -> (bool, Value) {
    let state = read_state();
    let current = current_version();
    let latest = state
        .get("latest")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let available = state
        .get("available")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && is_newer(&latest, &current);
    let latest_value = if latest.is_empty() {
        Value::Null
    } else {
        json!(latest)
    };
    (available, latest_value)
}

// ---------- update (запускает worker) ----------

pub fn cmd_update(args: &[String]) -> Result<Value> {
    if !args.iter().any(|a| a == "--yes") {
        return Ok(json!({"ok": false, "error": "нужно подтверждение: update --yes"}));
    }
    let state = read_state();
    if worker_busy_state(&state) || !lock_is_free() {
        return Ok(json!({"ok": false, "error": "обновление уже выполняется"}));
    }
    let current = current_version();
    let latest = state
        .get("latest")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !valid_version(&latest) || !is_newer(&latest, &current) {
        return Ok(json!({"ok": false, "error": "обновление не требуется"}));
    }
    let run_name = asset_name_for(&latest);
    let asset_name = state
        .get("assetName")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let asset_url = state
        .get("assetUrl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let tag = state.get("tag").and_then(Value::as_str).unwrap_or_default();
    if asset_name != run_name || asset_url != expected_asset_url(tag, &run_name) {
        return Ok(json!({"ok": false, "error": "ссылка на обновление не прошла проверку"}));
    }
    let sha_ok = state
        .get("sha256")
        .and_then(Value::as_str)
        .map(is_sha256)
        .unwrap_or(false);
    if !sha_ok {
        return Ok(json!({"ok": false, "error": "в релизе не найдена контрольная сумма SHA-256"}));
    }
    let mut state = state;
    set_worker_status(
        &mut state,
        "starting",
        &format!("Запуск обновления до {latest}…"),
    )?;
    // На Windows установщик заменяет exe в каталоге программы, поэтому worker
    // запускается из копии в кэше обновлений — иначе Setup не сможет
    // перезаписать работающий yandex-rclone-control.exe.
    #[cfg(windows)]
    let exe = {
        let src = platform::app_path("yandex-rclone-control");
        let cache = paths::update_cache_dir();
        let _ = fs::create_dir_all(&cache);
        let dst = cache.join(format!("update-worker-{latest}.exe"));
        let _ = fs::remove_file(&dst);
        match fs::copy(&src, &dst) {
            Ok(_) => dst,
            Err(_) => src,
        }
    };
    #[cfg(not(windows))]
    let exe = platform::app_path("yandex-rclone-control");
    if !platform::spawn_detached(&exe, &["update-worker", &latest]) {
        let _ = set_worker_status(
            &mut state,
            "error",
            "не удалось запустить процесс обновления",
        );
        return Ok(json!({"ok": false, "error": "не удалось запустить процесс обновления"}));
    }
    Ok(json!({"ok": true, "started": true, "version": latest}))
}

// ---------- update-worker ----------

pub fn cmd_update_worker(args: &[String]) -> Result<Value> {
    let version = args.first().map(String::as_str).unwrap_or("").trim();
    if !valid_version(version) {
        return Ok(json!({"ok": false, "error": "некорректная версия обновления"}));
    }
    let mut lock = platform::FileLock::new();
    if !lock.acquire(&paths::update_lock())? {
        // Другой worker уже работает — не трогаем его состояние.
        return Ok(json!({"ok": false, "error": "обновление уже выполняется"}));
    }
    let mut state = read_state();
    let result = run_worker(&mut state, version);
    if let Err(err) = &result {
        let _ = set_worker_status(&mut state, "error", &format!("{err:#}"));
    }
    lock.release();
    match result {
        Ok(path) => Ok(json!({"ok": true, "version": version, "downloaded": path})),
        Err(err) => Ok(json!({"ok": false, "error": format!("{err:#}")})),
    }
}

fn run_worker(state: &mut Map<String, Value>, version: &str) -> Result<String> {
    let current = current_version();
    if !is_newer(version, &current) {
        set_worker_status(state, "done", &format!("Уже установлена версия {current}"))?;
        return Ok(String::new());
    }
    let latest = state
        .get("latest")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if latest != version {
        bail!("версия в состоянии ({latest}) не совпадает с запрошенной ({version})");
    }
    let run_name = asset_name_for(version);
    let asset_name = state
        .get("assetName")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let asset_url = state
        .get("assetUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let tag = state
        .get("tag")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if asset_name != run_name || asset_url != expected_asset_url(&tag, &run_name) {
        bail!("ссылка на обновление не прошла проверку");
    }
    let expected_sha = state
        .get("sha256")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_default();
    if !is_sha256(&expected_sha) {
        bail!("в релизе не найдена контрольная сумма SHA-256");
    }
    let cache_dir = paths::update_cache_dir();
    fs::create_dir_all(&cache_dir)?;
    let target = cache_dir.join(&run_name);
    let part = cache_dir.join(format!("{run_name}.part"));
    let _ = fs::remove_file(&part);

    set_worker_status(state, "downloading", &format!("Скачивание {run_name}…"))?;
    let timeout = "1800";
    let mut command = Command::new("curl");
    command.args([
        "-fL",
        "-sS",
        "--retry",
        "3",
        "--retry-delay",
        "2",
        "--connect-timeout",
        "15",
        "--max-time",
        timeout,
        "-o",
        &part.to_string_lossy(),
        &asset_url,
    ]);
    hidden(&mut command);
    let output = command.output().context("не удалось запустить curl")?;
    if !output.status.success() {
        let _ = fs::remove_file(&part);
        bail!("не удалось скачать обновление: {}", output_tail(&output));
    }

    set_worker_status(state, "verifying", "Проверка контрольной суммы и версии…")?;
    let actual_sha = sha256_file(&part)?;
    if !actual_sha.eq_ignore_ascii_case(&expected_sha) {
        let _ = fs::remove_file(&part);
        bail!("контрольная сумма не совпадает (ожидалось {expected_sha}, получено {actual_sha})");
    }

    #[cfg(windows)]
    {
        let _ = fs::remove_file(&target);
        fs::rename(&part, &target).context("не удалось сохранить установщик")?;
        install_windows_setup(state, &target, version)?;
    }
    #[cfg(not(windows))]
    {
        let part_str = part.to_string_lossy().to_string();
        let version_output = run_with_timeout("sh", &[part_str.as_str(), "--version"], 60)
            .context("не удалось проверить версию установщика")?;
        let reported = String::from_utf8_lossy(&version_output.stdout)
            .trim()
            .to_string();
        if !version_output.status.success() || reported != version {
            let _ = fs::remove_file(&part);
            bail!(
                "установщик сообщил версию «{reported}» вместо {version}: {}",
                output_tail(&version_output)
            );
        }
        let _ = fs::remove_file(&target);
        fs::rename(&part, &target).context("не удалось сохранить установщик")?;
        let target_str = target.to_string_lossy().to_string();

        set_worker_status(state, "installing", &format!("Установка {version}…"))?;
        let output = run_with_timeout(
            "sh",
            &[target_str.as_str(), "--cli", "--stage", "update", "--json"],
            300,
        )
        .context("не удалось запустить установщик")?;
        if !output.status.success() {
            bail!("установщик завершился с ошибкой: {}", output_tail(&output));
        }
        let installed = current_version();
        if installed != version {
            bail!(
                "после установки версия {installed}, ожидалась {version}: {}",
                output_tail(&output)
            );
        }
    }
    let active = platform::service_control(&["is-active", "yandex-rclone-sync.service"])
        .map(|result| result.active())
        .unwrap_or(false);
    let message = if active {
        format!(
            "Обновлено до {version}. Перезапустите панель или виджет, чтобы применить интерфейс."
        )
    } else {
        format!("Обновлено до {version}, но служба синхронизации не активна — проверьте журнал.")
    };
    state.insert("available".into(), json!(false));
    state.insert("current".into(), json!(version));
    state.insert("downloaded".into(), json!(target.to_string_lossy()));
    state.insert("error".into(), Value::Null);
    set_worker_status(state, "done", &message)?;
    Ok(target.to_string_lossy().to_string())
}

/// Тихая установка обновления Windows через Inno Setup.
///
/// Установщик per-user, останавливает старые процессы в `PrepareToInstall` и
/// не трогает `config.json`/`state`. После установки обновляем `installed.json`,
/// `version` и запускаем новые sync и трей из каталога программы.
#[cfg(windows)]
fn install_windows_setup(
    state: &mut Map<String, Value>,
    setup: &Path,
    version: &str,
) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;

    set_worker_status(state, "installing", &format!("Установка {version}…"))?;
    let mut command = Command::new(setup);
    command.args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
    hidden(&mut command);
    let output = command
        .output()
        .context("не удалось запустить установщик Windows")?;
    if !output.status.success() {
        bail!(
            "установщик Windows завершился с ошибкой {}: {}",
            output.status,
            output_tail(&output)
        );
    }

    let install_dir = paths::install_dir();
    // Обновляем метаданные установки — при тихой установке движок не вызывается.
    let installed_path = paths::installed_path();
    let mut installed: Map<String, Value> = fs::read_to_string(&installed_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    installed.insert("version".into(), json!(version));
    installed.insert("installedAt".into(), json!(now_iso()));
    installed.insert(
        "prefix".into(),
        json!(install_dir.to_string_lossy().to_string()),
    );
    installed
        .entry("app".to_string())
        .or_insert_with(|| json!("yandex-rclone"));
    if let Some(parent) = installed_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(installed))?;
    text.push('\n');
    let tmp = installed_path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    yandex_rclone_core::replace_file(&tmp, &installed_path)?;
    let version_file = paths::share_dir().join("version");
    let _ = fs::write(&version_file, format!("{version}\n"));

    // Перезапускаем установленные компоненты новой версии.
    let sync = install_dir.join("yandex-rclone-sync.exe");
    if sync.exists() {
        let mut command = Command::new(&sync);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        if let Ok(child) = command.spawn() {
            let _ = fs::create_dir_all(paths::state_dir());
            let _ = fs::write(
                paths::state_dir().join("yandex-rclone-sync.pid"),
                child.id().to_string(),
            );
        }
    }
    let tray = install_dir.join("yandex-rclone-tray.exe");
    if tray.exists() {
        let _ = platform::spawn_detached(&tray, &[]);
    }
    // Дадим sync записать status.json, чтобы проверка версии/службы была честной.
    std::thread::sleep(std::time::Duration::from_millis(700));

    let installed_version = current_version();
    if installed_version != version {
        bail!("после установки версия {installed_version}, ожидалась {version}");
    }
    Ok(())
}

/// Проверка, что helper-функция доступна тестам модуля.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_and_validation() {
        assert_eq!(parse_version("v2.0.14"), Some((2, 0, 14)));
        assert!(is_newer("2.0.14", "2.0.13"));
        assert!(is_newer("v2.1.0", "2.0.99"));
        assert!(!is_newer("2.0.13", "2.0.13"));
        assert!(!is_newer("2.0.9", "2.0.10"));
        assert!(valid_version("2.0.14"));
        assert!(!valid_version("2.0.14/../../x"));
        assert!(!valid_version("latest"));
    }

    #[test]
    fn checksum_parsing() {
        let hash = "a".repeat(64);
        let sums = format!("\u{feff}{hash}  yandex-rclone-install-rust-2.0.14.run\n");
        assert_eq!(
            parse_checksum_file(&sums, "yandex-rclone-install-rust-2.0.14.run"),
            Some(hash.clone())
        );
        let notes = format!("SHA-256: `{hash}`");
        assert_eq!(parse_sha_from_notes(&notes), Some(hash));
        assert_eq!(parse_checksum_file("", "x"), None);
    }

    #[test]
    fn asset_url_validation() {
        let url = expected_asset_url("v2.0.14", "yandex-rclone-install-rust-2.0.14.run");
        assert!(url.starts_with(DOWNLOAD_PREFIX));
        assert_eq!(
            url,
            "https://github.com/wellpopoff/yandex-rclone/releases/download/v2.0.14/yandex-rclone-install-rust-2.0.14.run"
        );
        if cfg!(windows) {
            assert_eq!(asset_name_for("2.1.1"), "YandexDiskRclone-Setup-2.1.1.exe");
        } else {
            assert_eq!(
                asset_name_for("2.1.1"),
                "yandex-rclone-install-rust-2.1.1.run"
            );
        }
    }
}
