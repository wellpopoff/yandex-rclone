//! Rust-порт публичных ссылок Яндекс.Диска.
//!
//! Публикация/снятие — через `rclone link` (сам rclone не трогаем).
//! Загрузка при необходимости — `rclone copyto/copy`.

use anyhow::{anyhow, Context, Result};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use yandex_rclone_core::config::Config;
use yandex_rclone_core::now_iso;
use yandex_rclone_core::paths;
use yandex_rclone_core::platform;

const DIR_CONFIRM_FILES: u64 = 200;
const DIR_CONFIRM_BYTES: u64 = 500 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Copy,
    Open,
    Unlink,
}

#[derive(Clone, Copy)]
enum Pick {
    File,
    Dir,
}

struct Args {
    mode: Option<Mode>,
    pick: Option<Pick>,
    yes: bool,
    diagnose: bool,
    help: bool,
    paths: Vec<String>,
}

struct LinkSettings {
    enabled: bool,
    copy: bool,
    notify: bool,
    auto_upload: bool,
    remote: String,
}

impl LinkSettings {
    fn from(cfg: &Config) -> Self {
        let obj = cfg.links.as_object();
        let get_bool = |key: &str, default: bool| {
            obj.and_then(|map| map.get(key))
                .and_then(Value::as_bool)
                .unwrap_or(default)
        };
        let remote = obj
            .and_then(|map| map.get("remote"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_matches(':')
            .to_string();
        Self {
            enabled: get_bool("enabled", true),
            copy: get_bool("copyToClipboard", true),
            notify: get_bool("notify", true),
            auto_upload: get_bool("autoUpload", true),
            remote,
        }
    }
}

struct Target {
    remote: String,
    is_dir: bool,
    local: PathBuf,
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            gui_error(&format!("{err:#}"));
            std::process::exit(1);
        }
    }
}

fn run() -> Result<i32> {
    let args = parse_args()?;
    if args.help {
        print_usage();
        return Ok(0);
    }
    let cfg = Config::load(&paths::config_path());
    let settings = LinkSettings::from(&cfg);
    if args.diagnose {
        return diagnose(&args, &cfg, &settings);
    }
    if !settings.enabled {
        return Err(anyhow!("публичные ссылки отключены в настройках"));
    }
    let mode = args
        .mode
        .ok_or_else(|| anyhow!("укажите --copy, --open или --unlink"))?;
    let mut paths = args.paths.clone();
    if let Some(kind) = args.pick {
        let picked = pick(kind).ok_or_else(|| anyhow!("файл или папка не выбраны"))?;
        paths.push(picked.to_string_lossy().into_owned());
    }
    if paths.is_empty() {
        print_usage();
        return Ok(1);
    }
    let remote = pick_remote(&cfg, &settings);
    let mut urls: Vec<String> = Vec::new();

    for raw in &paths {
        let path = normalize_argument(raw);
        let target = local_to_remote(&path, &cfg, &remote)?;
        let mut lock = platform::FileLock::new();
        let lock_file = lock_path(&target.local);
        if !lock.acquire(&lock_file).map_err(|err| anyhow!(err))? {
            return Err(anyhow!(
                "этот файл уже обрабатывается — подождите пару секунд"
            ));
        }

        match mode {
            Mode::Unlink => {
                unpublish(&target)?;
                log_link(&format!(
                    "UNLINK {} {}",
                    target.remote,
                    target.local.display()
                ));
                if settings.notify {
                    platform::notify(
                        "Яндекс.Диск",
                        "Публикация отменена. Ссылка больше не работает.",
                    );
                }
            }
            Mode::Copy | Mode::Open => {
                let stat = cloud_stat(&target.remote);
                let need_upload = match &stat {
                    Some(value) => is_stale(value, &target.local),
                    None => true,
                };
                if need_upload {
                    if !settings.auto_upload {
                        return Err(anyhow!("файла нет в облаке, а autoUpload отключён"));
                    }
                    upload(&target, args.yes)?;
                }
                let url = publish(&target)?;
                log_link(&format!("PUBLISH {} -> {}", target.remote, url));
                if mode == Mode::Open {
                    open_url(&url);
                }
                if settings.notify {
                    platform::notify("Яндекс.Диск", &format!("Ссылка: {url}"));
                }
                urls.push(url);
            }
        }
        lock.release();
    }

    for url in &urls {
        println!("{url}");
    }
    if settings.copy && mode == Mode::Copy && !urls.is_empty() {
        platform::copy_to_clipboard(&urls.join("\n"));
    }
    Ok(0)
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        mode: None,
        pick: None,
        yes: false,
        diagnose: false,
        help: false,
        paths: Vec::new(),
    };
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--copy" => set_mode(&mut args, Mode::Copy)?,
            "--open" => set_mode(&mut args, Mode::Open)?,
            "--unlink" => set_mode(&mut args, Mode::Unlink)?,
            "--pick-file" => args.pick = Some(Pick::File),
            "--pick-dir" => args.pick = Some(Pick::Dir),
            "--diagnose" => args.diagnose = true,
            "--yes" | "-y" => args.yes = true,
            "--help" | "-h" => args.help = true,
            other if other.starts_with("--") => {
                return Err(anyhow!("неизвестный параметр: {other}"))
            }
            other => args.paths.push(other.to_string()),
        }
    }
    Ok(args)
}

fn set_mode(args: &mut Args, mode: Mode) -> Result<()> {
    if let Some(current) = args.mode {
        if current != mode {
            return Err(anyhow!("--copy, --open и --unlink взаимоисключающие"));
        }
    }
    args.mode = Some(mode);
    Ok(())
}

fn print_usage() {
    println!(
        "yandex-rclone-link — публичные ссылки Яндекс.Диска\n\n\
         yandex-rclone-link --copy  <файл|папка>...\n\
         yandex-rclone-link --open  <файл|папка>...\n\
         yandex-rclone-link --unlink <файл|папка>...\n\
         yandex-rclone-link --pick-file | --pick-dir\n\
         yandex-rclone-link --diagnose\n\
         --yes — без подтверждения загрузки больших папок"
    );
}

fn pick_remote(cfg: &Config, settings: &LinkSettings) -> String {
    if !settings.remote.is_empty() {
        settings.remote.clone()
    } else {
        cfg.remote.trim_matches(':').to_string()
    }
}

fn normalize_argument(value: &str) -> PathBuf {
    let text = value.trim();
    let text = text.strip_prefix("file://").unwrap_or(text);
    let text = text.strip_prefix("localhost").unwrap_or(text);
    PathBuf::from(percent_decode(text))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn local_to_remote(path: &Path, cfg: &Config, remote_name: &str) -> Result<Target> {
    let root = cfg.local_root_path();
    let root = root.canonicalize().unwrap_or(root);
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !resolved.exists() {
        return Err(anyhow!("файл не найден: {}", resolved.display()));
    }
    let relative = resolved.strip_prefix(&root).map_err(|_| {
        anyhow!(
            "«{}» вне папки синхронизации\n{}",
            path.display(),
            root.display()
        )
    })?;
    let relative = relative.to_string_lossy().replace('\\', "/");
    if relative.is_empty() || relative == "." {
        return Err(anyhow!(
            "нельзя опубликовать корень синхронизации — выберите папку внутри"
        ));
    }
    let folders: Vec<String> = cfg
        .folders
        .iter()
        .map(|folder| folder.trim_matches('/').to_string())
        .filter(|folder| !folder.is_empty())
        .collect();
    let folder = folders
        .iter()
        .filter(|folder| relative == **folder || relative.starts_with(&format!("{folder}/")))
        .max_by_key(|folder| folder.len())
        .cloned()
        .ok_or_else(|| {
            anyhow!(
                "эта папка не синхронизируется с Яндекс.Диском.\n\
                 Добавьте её в настройках виджета «Яндекс.Диск»."
            )
        })?;
    let inside = relative[folder.len()..].trim_start_matches('/').to_string();
    let remote_name = if remote_name.is_empty() {
        cfg.remote.trim_matches(':')
    } else {
        remote_name.trim_matches(':')
    };
    let remote_root = cfg.remote_root.trim_matches('/');
    let remote_path = [remote_root, folder.as_str(), inside.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("/");
    Ok(Target {
        remote: format!("{remote_name}:{remote_path}"),
        is_dir: resolved.is_dir(),
        local: resolved,
    })
}

fn cloud_stat(spec: &str) -> Option<Value> {
    let output = Command::new(rclone_path())
        .args(["lsjson", "--stat", spec])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: Value = serde_json::from_slice(&output.stdout).ok()?;
    if value.is_object() {
        Some(value)
    } else {
        None
    }
}

fn is_stale(stat: &Value, local: &Path) -> bool {
    if local.is_dir() {
        return false;
    }
    let Ok(meta) = fs::metadata(local) else {
        return false;
    };
    if let Some(size) = stat.get("Size").and_then(Value::as_u64) {
        if size != meta.len() {
            return true;
        }
    }
    false
}

fn upload(target: &Target, yes: bool) -> Result<()> {
    log_link(&format!(
        "UPLOAD {} {}",
        target.local.display(),
        target.remote
    ));
    if target.is_dir {
        if !yes && dir_is_large(&target.local) {
            if !gui_confirm(&format!(
                "Загрузить папку «{}» в облако для публикации?",
                target.local.display()
            )) {
                return Err(anyhow!("загрузка отменена"));
            }
        }
        let args = vec![
            "copy".to_string(),
            target.local.to_string_lossy().into_owned(),
            target.remote.clone(),
            "--create-empty-src-dirs".into(),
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
        ];
        let output = run_rclone(&args, 3600)?;
        if !output.status.success() {
            return Err(anyhow!(last_error(&output)));
        }
    } else {
        let args = vec![
            "copyto".to_string(),
            target.local.to_string_lossy().into_owned(),
            target.remote.clone(),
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
        ];
        let output = run_rclone(&args, 600)?;
        if !output.status.success() {
            return Err(anyhow!(last_error(&output)));
        }
    }
    Ok(())
}

fn dir_is_large(path: &Path) -> bool {
    fn walk(path: &Path, files: &mut u64, bytes: &mut u64) {
        if *files > DIR_CONFIRM_FILES || *bytes > DIR_CONFIRM_BYTES {
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                walk(&entry_path, files, bytes);
            } else {
                *files += 1;
                *bytes += entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            }
        }
    }
    let mut files = 0;
    let mut bytes = 0;
    walk(path, &mut files, &mut bytes);
    files > DIR_CONFIRM_FILES || bytes > DIR_CONFIRM_BYTES
}

fn publish(target: &Target) -> Result<String> {
    publish_raw(&target.remote, target.is_dir)
}

fn publish_raw(spec: &str, is_dir: bool) -> Result<String> {
    let spec = if is_dir && !spec.ends_with('/') {
        format!("{spec}/")
    } else {
        spec.to_string()
    };
    let output = run_rclone(&["link".to_string(), spec], 120)?;
    if !output.status.success() {
        return Err(anyhow!(last_error(&output)));
    }
    let lines: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    let url = lines
        .last()
        .cloned()
        .ok_or_else(|| anyhow!("Яндекс.Диск не вернул ссылку"))?;
    if !url.starts_with("http") {
        return Err(anyhow!(
            "неожиданный ответ Яндекс.Диска: {}",
            &url[..url.len().min(120)]
        ));
    }
    Ok(url)
}

fn unpublish(target: &Target) -> Result<()> {
    unpublish_raw(&target.remote, target.is_dir)
}

fn unpublish_raw(spec: &str, is_dir: bool) -> Result<()> {
    let spec = if is_dir && !spec.ends_with('/') {
        format!("{spec}/")
    } else {
        spec.to_string()
    };
    let output = run_rclone(&["link".to_string(), "--unlink".to_string(), spec], 120)?;
    let details = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    if output.status.success()
        || details.contains("no link path received")
        || details.contains("couldn't create public link")
    {
        return Ok(());
    }
    Err(anyhow!(last_line(&details)))
}

fn diagnose(_args: &Args, cfg: &Config, settings: &LinkSettings) -> Result<i32> {
    println!("== Яндекс.Диск: диагностика ссылок ==");
    println!(
        "настройки  : {} ({})",
        paths::config_path().display(),
        if paths::config_path().exists() {
            "найдены"
        } else {
            "НЕТ"
        }
    );
    println!("rclone     : {}", rclone_path());
    if let Some((major, minor)) = rclone_version() {
        let ok = (major, minor) >= (1, 66);
        println!(
            "rclone версия: {major}.{minor} ({})",
            if ok {
                "ok"
            } else {
                "устарела, для bisync нужна >= 1.66"
            }
        );
    }
    println!(
        "rclone.conf: {} ({})",
        paths::rclone_config().display(),
        if paths::rclone_config().exists() {
            "найден"
        } else {
            "НЕТ"
        }
    );
    println!("localRoot  : {}", cfg.local_root);
    println!("папки      : {}", cfg.folders.join(", "));
    let types = remote_types();
    println!("remote'ы   :");
    for (name, kind) in &types {
        println!("  {name}: {kind}");
    }
    let remote = pick_remote(cfg, settings);
    println!("remote ссылок: {remote}");
    let features = backend_features(&remote);
    let public_link = features
        .get("Features")
        .and_then(|value| value.get("PublicLink"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    println!("PublicLink : {public_link}");
    println!();

    let mut problems = 0;
    if !_args.paths.is_empty() {
        for raw in &_args.paths {
            let path = normalize_argument(raw);
            println!("путь: {}", path.display());
            match local_to_remote(&path, cfg, &remote) {
                Ok(target) => {
                    println!(
                        "  -> {} ({})",
                        target.remote,
                        if target.is_dir {
                            "папка"
                        } else {
                            "файл"
                        }
                    );
                    let found = cloud_stat(&target.remote).is_some();
                    println!("  в облаке: {}", if found { "да" } else { "нет" });
                    if !found {
                        problems += 1;
                    }
                }
                Err(err) => {
                    println!("  ошибка: {}", first_line(&format!("{err:#}")));
                    problems += 1;
                }
            }
        }
        println!();
    }

    println!("== тестовая публикация в корне диска ==");
    let spec = format!("{remote}:__rclone_link_test__.txt");
    let tmp = std::env::temp_dir().join("rclone-link-test.txt");
    let test_ok = (|| -> Result<bool> {
        fs::write(&tmp, "yandex-rclone-link test\n")?;
        let upload_args = vec![
            "copyto".to_string(),
            tmp.to_string_lossy().into_owned(),
            spec.clone(),
            "--log-level".into(),
            "ERROR".into(),
        ];
        let output = run_rclone(&upload_args, 120)?;
        if !output.status.success() {
            println!("1. загрузка  : ОШИБКА — {}", last_error(&output));
            return Ok(false);
        }
        println!("1. загрузка  : ok");
        let url = match publish_raw(&spec, false) {
            Ok(url) => url,
            Err(err) => {
                println!(
                    "2. публикация: ОШИБКА — {}",
                    first_line(&format!("{err:#}"))
                );
                return Ok(false);
            }
        };
        println!("2. ссылка    : {url}");
        let code = http_status(&url);
        let ok = code == "200";
        println!(
            "3. проверка  : {} — HTTP {code}",
            if ok { "ok" } else { "ОШИБКА" }
        );
        Ok(ok)
    })();
    let _ = unpublish_raw(&spec, false);
    let _ = run_rclone(
        &[
            "deletefile".to_string(),
            spec.clone(),
            "--log-level".into(),
            "ERROR".into(),
        ],
        60,
    );
    let _ = fs::remove_file(&tmp);
    println!();
    if test_ok.unwrap_or(false) && problems == 0 {
        println!("Итог: ссылки работают.");
        Ok(0)
    } else {
        println!("Итог: есть проблемы — см. сообщения выше.");
        Ok(1)
    }
}

fn remote_types() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(output) = Command::new(rclone_path())
        .args(["config", "dump"])
        .output()
    else {
        return map;
    };
    if !output.status.success() {
        return map;
    }
    if let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&output.stdout) {
        for (name, cfg) in obj {
            if let Some(kind) = cfg.get("type").and_then(Value::as_str) {
                map.insert(name, kind.to_string());
            }
        }
    }
    map
}

fn backend_features(remote: &str) -> Value {
    let target = format!("{remote}:");
    let Ok(output) = Command::new(rclone_path())
        .args(["backend", "features", &target])
        .output()
    else {
        return Value::Null;
    };
    if !output.status.success() {
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap_or(Value::Null)
}

/// Мажорная и минорная версии rclone (`rclone version` → «rclone v1.76.0»).
fn rclone_version() -> Option<(u64, u64)> {
    let output = Command::new(rclone_path()).arg("version").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?;
    let version = line.split_whitespace().nth(1)?.trim_start_matches('v');
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

fn http_status(url: &str) -> String {
    // Яндекс отдаёт капчу/403 на запросы без браузерного User-Agent и только
    // с ним перенаправляет на страницу файла, поэтому проверяем как браузер.
    let Ok(output) = Command::new("curl")
        .args([
            "-sL",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "-A",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36",
            "--max-time",
            "30",
            url,
        ])
        .output()
    else {
        return "?".to_string();
    };
    if !output.status.success() {
        return "?".to_string();
    }
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn pick(kind: Pick) -> Option<PathBuf> {
    if cfg!(windows) {
        let chosen = match kind {
            Pick::File => platform::pick_file("Выберите файл", ""),
            Pick::Dir => platform::pick_folder("Выберите папку", ""),
        };
        return chosen.map(PathBuf::from);
    }
    if cfg!(target_os = "macos") {
        let script = match kind {
            Pick::File => "POSIX path of (choose file with prompt \"Выберите файл\")",
            Pick::Dir => "POSIX path of (choose folder with prompt \"Выберите папку\")",
        };
        let output = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?;
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(PathBuf::from(path));
            }
        }
        return None;
    }
    let (kdialog, zenity): (Vec<&str>, Vec<&str>) = match kind {
        Pick::File => (vec!["--getopenfilename"], vec!["--file-selection"]),
        Pick::Dir => (
            vec!["--getexistingdirectory"],
            vec!["--file-selection", "--directory"],
        ),
    };
    for (program, args) in [("kdialog", kdialog), ("zenity", zenity)] {
        if let Ok(output) = Command::new(program).args(&args).output() {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    return Some(PathBuf::from(path));
                }
            }
        }
    }
    None
}

fn gui_confirm(text: &str) -> bool {
    if cfg!(windows) {
        return platform::confirm("Яндекс.Диск", text);
    }
    if cfg!(target_os = "macos") {
        let script = format!(
            "display dialog {} buttons {{\"Отмена\",\"OK\"}} default button \"OK\" with title \"Яндекс.Диск\"",
            serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
        );
        return Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
    }
    if Command::new("kdialog")
        .args(["--yesno", text])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
    {
        return true;
    }
    Command::new("zenity")
        .args(["--question", "--text", text])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn gui_error(text: &str) {
    if cfg!(windows) {
        platform::message("Яндекс.Диск", text);
        return;
    }
    if cfg!(target_os = "macos") {
        let script = format!(
            "display dialog {} buttons {{\"OK\"}} default button \"OK\" with icon stop with title \"Яндекс.Диск\"",
            serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
        );
        if Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
        {
            return;
        }
        eprintln!("{text}");
        return;
    }
    if Command::new("kdialog")
        .args(["--title", "Яндекс.Диск", "--error", text])
        .status()
        .is_ok()
    {
        return;
    }
    if Command::new("zenity")
        .args(["--error", "--title", "Яндекс.Диск", "--text", text])
        .status()
        .is_ok()
    {
        return;
    }
    eprintln!("{text}");
}

fn open_url(url: &str) {
    platform::open_url(url);
}

fn log_link(message: &str) {
    let path = paths::state_dir().join("logs/link.log");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {}", now_iso(), message);
    }
}

fn lock_path(local: &Path) -> PathBuf {
    let mut hasher = Sha1::new();
    hasher.update(local.to_string_lossy().as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    paths::state_dir()
        .join("link-locks")
        .join(format!("{}.lock", &digest[..16]))
}

fn rclone_path() -> String {
    platform::rclone_path()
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
        Command::new(rclone_path())
            .args(args)
            .output()
            .context("не удалось запустить rclone")
    }
}

fn last_error(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if let Some(line) = stderr.lines().rev().find(|line| !line.trim().is_empty()) {
        return line.trim().to_string();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Some(line) = stdout.lines().rev().find(|line| !line.trim().is_empty()) {
        return line.trim().to_string();
    }
    format!("rclone завершился с кодом {:?}", output.status.code())
}

fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_string())
        .unwrap_or_else(|| "неизвестная ошибка".to_string())
}

fn first_line(text: &str) -> String {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_string())
        .unwrap_or_else(|| "ошибка".to_string())
}
