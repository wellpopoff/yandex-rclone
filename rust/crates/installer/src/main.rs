//! Rust-движок установщика yandex-rclone (Linux).
//!
//! Совместим по протоколу с `engine.py`/`engine.sh`:
//!   --stage check|folders|install|uninstall --json --payload DIR --prefix DIR
//! и печатает JSON-события step/log/done/error (check — один JSON-объект).

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use yandex_rclone_core::config::Config;
use yandex_rclone_core::now_iso;
use yandex_rclone_core::paths;
use yandex_rclone_core::platform;

const REMOTE: &str = "yandex";
const PLASMOID_ID: &str = "org.yandex.rclone";

#[derive(Default, Clone)]
struct Args {
    stage: String,
    payload: String,
    prefix: String,
    payload_sha: String,
    json: bool,
    local_root: String,
    mount_point: String,
    interval: String,
    folders: String,
    folders_file: String,
    parent: String,
    conflict: String,
    conflict_loser: String,
    autostart: String,
    panel_widget: String,
    dolphin: String,
    desktop_shortcut: bool,
    clean_config: bool,
    skip_deps: bool,
    skip_rclone: bool,
    skip_oauth: bool,
    skip_service: bool,
    purge_data: bool,
    keep_data: bool,
    version: bool,
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err:#}");
            std::process::exit(1);
        }
    };
    if let Err(err) = run(&args) {
        if args.json {
            emit("error", json!({"text": format!("{err:#}")}));
        } else {
            eprintln!("✗ {err:#}");
        }
        std::process::exit(1);
    }
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        autostart: "on".into(),
        panel_widget: "on".into(),
        dolphin: "on".into(),
        ..Default::default()
    };
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        let mut value = || iter.next().unwrap_or_default();
        match arg.as_str() {
            "--stage" => args.stage = value(),
            "--payload" => args.payload = value(),
            "--prefix" => args.prefix = value(),
            "--payload-sha" => args.payload_sha = value(),
            "--json" => args.json = true,
            "--local-root" => args.local_root = value(),
            "--mount-point" => args.mount_point = value(),
            "--interval" => args.interval = value(),
            "--folders" => args.folders = value(),
            "--folders-file" => args.folders_file = value(),
            "--parent" => args.parent = value(),
            "--conflict" => args.conflict = value(),
            "--conflict-loser" => args.conflict_loser = value(),
            "--autostart" => args.autostart = value(),
            "--panel-widget" => args.panel_widget = value(),
            "--dolphin" => args.dolphin = value(),
            "--desktop-shortcut" => args.desktop_shortcut = true,
            "--clean-config" => args.clean_config = true,
            "--skip-deps" => args.skip_deps = true,
            "--skip-rclone" => args.skip_rclone = true,
            "--skip-oauth" => args.skip_oauth = true,
            "--skip-service" => args.skip_service = true,
            "--purge-data" => args.purge_data = true,
            "--keep-data" => args.keep_data = true,
            "--version" => args.version = true,
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            other => return Err(anyhow!("неизвестный параметр: {other}")),
        }
    }
    Ok(args)
}

fn print_usage() {
    println!(
        "yandex-rclone-installer — движок установки (Linux)\n\n\
         --stage check|folders|install|uninstall --json\n\
         --payload DIR --prefix DIR\n\
         --local-root DIR --folders \"A,B\" | --folders-file FILE\n\
         --interval MIN --conflict newer|older|larger|smaller|path1|path2|none --conflict-loser pathname|num|delete\n\
         --autostart on|off --panel-widget on|off --dolphin on|off\n\
         --desktop-shortcut --clean-config --skip-service --purge-data --keep-data"
    );
}

fn run(args: &Args) -> Result<()> {
    let prefix = if args.prefix.is_empty() {
        if cfg!(windows) {
            paths::install_dir().to_string_lossy().into_owned()
        } else {
            paths::home().to_string_lossy().into_owned()
        }
    } else {
        expand_home(&args.prefix)
    };
    let workdir = if args.payload.is_empty() {
        default_payload()
    } else {
        PathBuf::from(&args.payload)
    };
    let version = fs::read_to_string(workdir.join("VERSION"))
        .unwrap_or_else(|_| "2.1.4".into())
        .trim()
        .to_string();
    if args.version {
        println!("{version}");
        return Ok(());
    }
    match args.stage.as_str() {
        "check" => stage_check(args, &workdir, &prefix),
        "folders" => stage_folders(args),
        "install" => stage_install(args, &workdir, &prefix, &version, false),
        "update" => stage_install(args, &workdir, &prefix, &version, true),
        "uninstall" => stage_uninstall(args, &prefix),
        other => Err(anyhow!("неизвестный этап: {other}")),
    }
}

fn default_payload() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .and_then(|bin| bin.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn expand_home(value: &str) -> String {
    if value == "~" {
        return paths::home().to_string_lossy().into_owned();
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return paths::home().join(rest).to_string_lossy().into_owned();
    }
    value.to_string()
}

fn is_home(prefix: &str) -> bool {
    Path::new(prefix) == paths::home()
}

fn bin_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn emit(event: &str, data: Value) {
    let mut object = Map::new();
    object.insert("event".into(), json!(event));
    if let Value::Object(map) = data {
        for (key, value) in map {
            object.insert(key, value);
        }
    }
    println!("{}", Value::Object(object));
}

fn step(args: &Args, text: &str) {
    if args.json {
        emit("step", json!({"text": text}));
    } else {
        println!("\n==> {text}");
    }
}

fn log_line(args: &Args, text: &str) {
    if args.json {
        emit("log", json!({"text": text}));
    } else {
        println!("{text}");
    }
}

fn have(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).exists();
    }
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                dir.join(program).exists() || dir.join(format!("{program}.exe")).exists()
            })
        })
        .unwrap_or(false)
}

/// Сравнивает /proc/<pid>/exe с целевым бинарём (без суффикса " (deleted)").
#[cfg(target_os = "linux")]
fn proc_exe_matches(pid: &str, target: &Path) -> bool {
    let Ok(exe) = fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let text = exe.to_string_lossy();
    let text = text.strip_suffix(" (deleted)").unwrap_or(&text);
    Path::new(text) == target
}

/// Идёт ли уже процесс именно этого бинаря.
fn process_running(target: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        return fs::read_dir("/proc")
            .map(|entries| {
                entries.flatten().any(|entry| {
                    let pid = entry.file_name();
                    proc_exe_matches(&pid.to_string_lossy(), target)
                })
            })
            .unwrap_or(false);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        Command::new("pgrep")
            .args(["-f", &format!("/{name}")])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

/// Завершает только процессы с указанным исполняемым файлом.
fn kill_by_exe(target: &Path) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let pid = entry.file_name();
                let pid = pid.to_string_lossy();
                if proc_exe_matches(&pid, target) {
                    let _ = Command::new("kill").arg(pid.as_ref()).status();
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let _ = Command::new("pkill")
            .args(["-f", &format!("/{name}")])
            .status();
    }
}

/// XDG-автозапуск трея (Linux).
fn tray_autostart_path(prefix: &str) -> PathBuf {
    Paths::new(prefix)
        .config
        .parent()
        .unwrap()
        .join("autostart/yandex-rclone-tray.desktop")
}

/// Оборачивает команду в timeout/gtimeout, если они есть в системе.
/// Это защищает долгие обходы rclone от бесконечного ожидания.
fn command_with_timeout(program: &str, secs: u64) -> Command {
    #[cfg(unix)]
    {
        for runner in ["timeout", "gtimeout"] {
            if have(runner) {
                let mut cmd = Command::new(runner);
                cmd.arg(format!("{secs}s")).arg(program);
                return cmd;
            }
        }
    }
    let _ = secs;
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn command_output(program: &str, args: &[&str]) -> Option<Output> {
    let mut command = Command::new(program);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.output().ok()
}

fn last_line(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if let Some(line) = stderr.lines().rev().find(|line| !line.trim().is_empty()) {
        return line.trim().to_string();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Some(line) = stdout.lines().rev().find(|line| !line.trim().is_empty()) {
        return line.trim().to_string();
    }
    format!("код {:?}", output.status.code())
}

fn rclone_path(workdir: &Path) -> String {
    if let Ok(value) = std::env::var("RCLONE") {
        if !value.is_empty() {
            return value;
        }
    }
    let exe = if cfg!(windows) {
        "rclone.exe"
    } else {
        "rclone"
    };
    let payload = workdir.join(exe);
    if payload.exists() {
        return payload.to_string_lossy().into_owned();
    }
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            let candidate = dir.join(exe);
            if candidate.exists() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    for candidate in [
        paths::bin_dir().join(exe),
        paths::home().join(".local/bin").join(exe),
    ] {
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    "rclone".to_string()
}

fn rclone_version(workdir: &Path) -> Option<String> {
    let output = command_output(&rclone_path(workdir), &["version"])?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(ToString::to_string)
}

fn is_kde() -> bool {
    let desktop = format!(
        "{} {}",
        std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        std::env::var("DESKTOP_SESSION").unwrap_or_default()
    )
    .to_lowercase();
    desktop.contains("kde")
        || desktop.contains("plasma")
        || std::env::var("KDE_FULL_SESSION").is_ok()
        || std::env::var("KDE_SESSION_VERSION").is_ok()
}

fn plasma6() -> bool {
    std::env::var("KDE_SESSION_VERSION")
        .map(|v| v == "6")
        .unwrap_or(false)
        || have("plasmashell")
}

fn tcp_ok(host: &str, port: u16) -> bool {
    let Ok(mut addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    addrs.any(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok())
}

fn disk_free(path: &str) -> Option<u64> {
    if cfg!(windows) {
        let quoted = format!("'{}'", path.replace('\'', "''"));
        let script = format!("(Get-Item {}).PSDrive.Free", quoted);
        let output = command_output(
            "powershell",
            &["-NoProfile", "-NonInteractive", "-Command", &script],
        )?;
        if !output.status.success() {
            return None;
        }
        return String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u64>()
            .ok();
    }
    let output = command_output("df", &["-k", path])?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().nth(1)?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    fields.get(3)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

fn read_json(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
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

// ---------- check ----------

fn stage_check(args: &Args, workdir: &Path, prefix: &str) -> Result<()> {
    let mut items: Vec<Value> = Vec::new();
    let mut item = |id: &str, title: &str, ok: bool, detail: &str, required: bool, hint: &str| {
        items.push(json!({
            "id": id, "title": title, "ok": ok, "detail": detail,
            "required": required, "hint": hint
        }));
    };
    let rclone = rclone_path(workdir);
    let rver = rclone_version(workdir).unwrap_or_else(|| "не найден".into());
    item(
        "rclone",
        "rclone",
        rclone != "rclone" || have("rclone"),
        &rver,
        true,
        "положите rclone в payload или в PATH",
    );
    if cfg!(windows) {
        let conflict = command_output("tasklist", &["/FI", "IMAGENAME eq yandex-disk.exe", "/NH"])
            .map(|output| String::from_utf8_lossy(&output.stdout).contains("yandex-disk.exe"))
            .unwrap_or(false);
        item(
            "conflicts",
            "Нет конфликтующих программ",
            !conflict,
            if conflict {
                "запущен официальный клиент Яндекс.Диск"
            } else {
                "конфликтов нет"
            },
            false,
            "закройте официальный клиент",
        );
    } else if cfg!(target_os = "macos") {
        item(
            "launchd",
            "launchd (launchctl)",
            have("launchctl"),
            "launchctl",
            true,
            "нужен launchd (входит в macOS)",
        );
    } else {
        item(
            "systemd",
            "systemd (systemctl --user)",
            have("systemctl"),
            "systemctl",
            true,
            "нужен systemd",
        );
        item(
            "kde",
            "KDE Plasma",
            is_kde(),
            if plasma6() { "Plasma 6" } else { "KDE" },
            false,
            "виджет панели — только для KDE",
        );
    }
    if !cfg!(windows) {
        for (id, title, program, required, hint) in [
            ("curl", "curl", "curl", false, "нужен для загрузки"),
            ("tar", "tar", "tar", false, "tar"),
            ("unzip", "unzip", "unzip", false, "unzip"),
        ] {
            item(id, title, have(program), program, required, hint);
        }
    }
    if !cfg!(windows) && !cfg!(target_os = "macos") {
        item(
            "kbuildsycoca6",
            "kbuildsycoca6 (Dolphin)",
            have("kbuildsycoca6"),
            "kbuildsycoca6",
            false,
            "kio",
        );
        item(
            "kdialog",
            "kdialog (диалоги)",
            have("kdialog"),
            "kdialog",
            false,
            "kde-cli-tools",
        );
    }
    let net = tcp_ok("cloud-api.yandex.net", 443);
    item(
        "net-yandex",
        "Доступ к API Яндекса",
        net,
        if net { "OK" } else { "нет связи" },
        true,
        "проверьте интернет",
    );
    item(
        "net-rclone",
        "Доступ к rclone.org",
        tcp_ok("downloads.rclone.org", 443),
        "downloads.rclone.org",
        false,
        "нужен для загрузки rclone",
    );

    let installed = {
        let value = read_json(&Paths::new(prefix).installed);
        if value.is_object() {
            value
        } else if Paths::new(prefix)
            .bin
            .join(bin_name("yandex-rclone-sync"))
            .exists()
        {
            json!({"version": "earlier", "installedAt": "", "legacy": true})
        } else {
            Value::Null
        }
    };
    let config = read_json(&Paths::new(prefix).config.join("config.json"));
    let cfg_root = config
        .get("localRoot")
        .and_then(Value::as_str)
        .unwrap_or("");
    let folders = config.get("folders").cloned().unwrap_or(json!([]));
    let interval = config
        .get("intervalSeconds")
        .and_then(Value::as_i64)
        .unwrap_or(600);
    let resolve = config
        .get("conflictResolve")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let integration = config.get("integration").cloned().unwrap_or(json!({}));
    let access = !folders.as_array().map(|a| a.is_empty()).unwrap_or(true)
        && paths::rclone_config().exists();
    let service = if cfg!(windows) {
        platform::service_control(&["is-active", "yandex-rclone-sync.service"])
            .map(|result| {
                if result.active() {
                    "active".to_string()
                } else {
                    "inactive".to_string()
                }
            })
            .unwrap_or_else(|| "inactive".into())
    } else if is_home(prefix) && cfg!(target_os = "macos") {
        command_output(
            "sh",
            &[
                "-c",
                "launchctl print \"gui/$(id -u)/com.yandex.rclone\" 2>/dev/null | grep -q 'state = running' && echo active || echo inactive",
            ],
        )
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "inactive".into())
    } else if have("systemctl") && is_home(prefix) {
        command_output(
            "systemctl",
            &["--user", "is-active", "yandex-rclone-sync.service"],
        )
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "inactive".into())
    } else {
        "inactive".into()
    };
    let free = disk_free(prefix).or_else(|| disk_free("."));
    let required_ok = items.iter().all(|item| {
        item.get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            == false
            || item.get("ok").and_then(Value::as_bool).unwrap_or(false)
    });
    let result = json!({
        "os": format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        "pkg": if cfg!(windows) { "" } else if cfg!(target_os = "macos") { "brew" } else { "dnf" },
        "arch": std::env::consts::ARCH,
        "kde": is_kde(),
        "plasma6": plasma6(),
        "prefix": prefix,
        "installed": installed,
        "config": {
            "localRoot": cfg_root,
            "folders": folders,
            "intervalSeconds": interval,
            "conflictResolve": resolve,
            "integration": integration,
        },
        "access": access,
        "service": service,
        "deps": items,
        "deps_ok": required_ok,
        "free": free,
    });
    println!("{}", serde_json::to_string(&result)?);
    let _ = args;
    Ok(())
}

// ---------- folders ----------

fn stage_folders(args: &Args) -> Result<()> {
    let workdir = if args.payload.is_empty() {
        default_payload()
    } else {
        PathBuf::from(&args.payload)
    };
    let cfg = Config::load(&paths::config_path());
    let parent = args.parent.trim().trim_matches('/').to_string();
    let step_text = if parent.is_empty() {
        "Загрузка списка папок из облака".to_string()
    } else {
        format!("Загрузка подпапок: {parent}")
    };
    step(args, &step_text);
    let rclone = rclone_path(&workdir);
    // Ленивая загрузка: только непосредственные подпапки (без рекурсии),
    // чтобы шаг выбора папок открывался за секунды даже на большом облаке.
    let mut command = command_with_timeout(&rclone, 90);
    let target = cfg.remote_path(&parent);
    command.args(["lsf", &target, "--dirs-only", "--max-depth", "1"]);
    for pattern in &cfg.excludes {
        command.arg("--exclude").arg(pattern);
    }
    let output = command.output().context("не удалось запустить rclone")?;
    if output.status.code() == Some(124) {
        return Err(anyhow!("обход облака превысил 90 секунд"));
    }
    if !output.status.success() {
        return Err(anyhow!("{}", last_line(&output)));
    }
    let items: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let name = line.trim_end_matches('/');
            if parent.is_empty() {
                name.to_string()
            } else {
                format!("{parent}/{name}")
            }
        })
        .collect();
    if args.json {
        emit(
            "folders",
            json!({"items": items, "parent": parent, "lazy": true}),
        );
    } else {
        for item in &items {
            println!("{item}");
        }
    }
    Ok(())
}

// ---------- paths ----------

struct Paths {
    prefix: PathBuf,
    bin: PathBuf,
    config: PathBuf,
    state: PathBuf,
    share: PathBuf,
    plasmoid: PathBuf,
    unit: PathBuf,
    servicemenu: PathBuf,
    applications: PathBuf,
    icons: PathBuf,
    backup: PathBuf,
    installed: PathBuf,
    version_file: PathBuf,
    /// macOS: ~/Applications/yandex-rclone.app (в тестовом prefix — <prefix>/Applications/...).
    mac_app: PathBuf,
}

impl Paths {
    fn new(prefix: &str) -> Self {
        let root = PathBuf::from(prefix);
        if cfg!(windows) {
            // Windows: `prefix` — каталог установки (Programs\yandex-rclone),
            // а настройки/состояние — стандартные каталоги приложения.
            let config = paths::config_dir();
            let state = paths::state_dir();
            let share = paths::share_dir();
            return Self {
                prefix: root.clone(),
                bin: root.clone(),
                config,
                state: state.clone(),
                share: share.clone(),
                plasmoid: root.join("plasmoid"),
                unit: root.join("unused-plist"),
                servicemenu: root.join("unused-servicemenu"),
                applications: root.join("unused-applications"),
                icons: root.join("icons"),
                backup: state.join("backup"),
                installed: share.join("installed.json"),
                version_file: share.join("version"),
                mac_app: root.join("unused-app"),
            };
        }
        if cfg!(target_os = "macos") {
            let base = root
                .join("Library")
                .join("Application Support")
                .join("yandex-rclone");
            return Self {
                prefix: root.clone(),
                bin: base.join("bin"),
                config: base.clone(),
                state: base.join("state"),
                share: base.clone(),
                plasmoid: base.join("plasmoid"),
                unit: root
                    .join("Library")
                    .join("LaunchAgents")
                    .join("com.yandex.rclone.plist"),
                servicemenu: base.join("servicemenu"),
                applications: base.join("Applications"),
                icons: base.join("icons"),
                backup: base.join("backup"),
                installed: base.join("installed.json"),
                version_file: base.join("version"),
                mac_app: root.join("Applications").join("yandex-rclone.app"),
            };
        }
        let local = root.join(".local");
        let config = root.join(".config/yandex-rclone");
        Self {
            prefix: root.clone(),
            bin: local.join("bin"),
            config: config.clone(),
            state: local.join("state/yandex-rclone"),
            share: local.join("share/yandex-rclone"),
            plasmoid: local.join("share/plasma/plasmoids/org.yandex.rclone"),
            unit: root.join(".config/systemd/user/yandex-rclone-sync.service"),
            servicemenu: local.join("share/kio/servicemenus/yandex-rclone-link.desktop"),
            applications: local.join("share/applications/yandex-rclone.desktop"),
            icons: local.join("share/icons/hicolor/scalable/apps"),
            backup: local.join("share/yandex-rclone/backup"),
            installed: local.join("share/yandex-rclone/installed.json"),
            version_file: local.join("share/yandex-rclone/version"),
            mac_app: root.join("unused-app"),
        }
    }
}

// ---------- install ----------

fn stage_install(
    args_in: &Args,
    workdir: &Path,
    prefix: &str,
    version: &str,
    preserve_config: bool,
) -> Result<()> {
    let p = Paths::new(prefix);
    // Режим обновления: берём локальный корень/папки/интеграции из текущего
    // config.json, а сам config.json не перезаписываем.
    let existing_cfg = if preserve_config {
        let value = read_json(&p.config.join("config.json"));
        if value.is_object() {
            Some(value)
        } else {
            None
        }
    } else {
        None
    };
    let preserve = preserve_config && existing_cfg.is_some();
    let mut effective = args_in.clone();
    if let Some(cfg) = &existing_cfg {
        if let Some(value) = cfg.get("localRoot").and_then(Value::as_str) {
            effective.local_root = value.to_string();
        }
        if let Some(value) = cfg.get("requireMount").and_then(Value::as_str) {
            effective.mount_point = value.to_string();
        }
        if let Some(items) = cfg.get("folders").and_then(Value::as_array) {
            effective.folders = items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",");
        }
        if let Some(integration) = cfg.get("integration") {
            if let Some(value) = integration.get("autostart").and_then(Value::as_str) {
                effective.autostart = value.to_string();
            }
            if let Some(value) = integration.get("panelWidget").and_then(Value::as_str) {
                effective.panel_widget = value.to_string();
            }
            if let Some(value) = integration.get("dolphin").and_then(Value::as_str) {
                effective.dolphin = value.to_string();
            }
            if let Some(value) = integration.get("desktopShortcut").and_then(Value::as_bool) {
                effective.desktop_shortcut = value;
            }
        }
        effective.skip_oauth = true;
    }
    let args = &effective;

    if args.local_root.is_empty() {
        return Err(anyhow!("не выбрана локальная папка"));
    }
    let local_root = PathBuf::from(expand_home(&args.local_root));
    fs::create_dir_all(&local_root)?;
    let local_root = normalize_path(local_root.canonicalize().unwrap_or(local_root));
    let folders = read_folders(args)?;
    if folders.is_empty() {
        return Err(anyhow!("не выбраны папки для синхронизации"));
    }
    let folders = normalize_folders(&folders);
    if !args.skip_oauth && !paths::rclone_config().exists() {
        return Err(anyhow!("доступ к Яндекс.Диску не настроен"));
    }

    step(args, "Установка файлов");
    // Перед заменой exe гасим запущенные sync/трей: на Windows занятый файл
    // нельзя перезаписать (os error 32). В конце установки они стартуют снова.
    stop_existing(args, prefix);
    let stamp = now_iso()
        .replace(':', "-")
        .replace('+', "-")
        .replace('T', "-");
    let backup = p.backup.join(format!("install-{stamp}"));
    fs::create_dir_all(&backup)?;
    let mut dirs = vec![&p.bin, &p.config, &p.state, &p.share, &p.icons, &p.backup];
    if !cfg!(windows) {
        dirs.push(&p.plasmoid);
    }
    for dir in dirs {
        fs::create_dir_all(dir)?;
    }
    if !cfg!(windows) {
        for path in [&p.servicemenu, &p.applications, &p.unit] {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
        }
    }

    let scripts = [
        "yandex-rclone-sync",
        "yandex-rclone-control",
        "yandex-rclone-link",
        "yandex-rclone-menu",
        "yandex-rclone-setup-oauth",
        "yandex-rclone-setup-webdav",
        "yandex-rclone-tray",
        // Конфигуратор/панель: его запускает трей и пункт «Настройки» (control settings).
        "yandex-rclone-installer-gui",
    ];
    for name in scripts {
        let is_gui = name == "yandex-rclone-installer-gui";
        let file = if cfg!(windows) && is_gui {
            // В Windows-пакете конфигуратор называется YandexDiskConfigurator.exe.
            "YandexDiskConfigurator.exe".to_string()
        } else {
            bin_name(name)
        };
        let candidates: Vec<PathBuf> = if cfg!(windows) && is_gui {
            vec![
                workdir.join("bin").join("YandexDiskConfigurator.exe"),
                workdir.join("YandexDiskConfigurator.exe"),
                workdir.join("bin").join("yandex-rclone-installer-gui.exe"),
                workdir.join("yandex-rclone-installer-gui.exe"),
            ]
        } else {
            vec![workdir.join("bin").join(&file), workdir.join(&file)]
        };
        let source = candidates.into_iter().find(|path| path.exists());
        let Some(source) = source else {
            log_line(args, &format!("! в payload нет {file}"));
            continue;
        };
        let target = p.bin.join(&file);
        if same_file(&source, &target) {
            continue;
        }
        // Конфигуратор крупный (15 МБ) и восстанавливается из payload —
        // в резервные копии его не кладём, иначе 3 бэкапа = ~78 МБ.
        if target.exists() && !is_gui {
            let _ = fs::copy(&target, backup.join(&file));
        }
        copy_file(&source, &target)?;
        set_mode(&target, 0o755);
    }

    if workdir.join("share/icons").is_dir() {
        copy_dir_all(&workdir.join("share/icons"), &p.icons)?;
        let idle = p.icons.join("yd-idle.svg");
        if idle.exists() {
            let _ = fs::copy(idle, p.icons.join("yandex-rclone.svg"));
        }
    }
    if cfg!(windows) && workdir.join("icons").is_dir() {
        // .ico/.png для трея Windows (кладёт rust/packaging).
        copy_dir_all(&workdir.join("icons"), &p.icons)?;
    }
    if !cfg!(windows) && !cfg!(target_os = "macos") && workdir.join("plasmoid").is_dir() {
        copy_dir_all(&workdir.join("plasmoid"), &p.plasmoid)?;
        // Rust-плазмоид не использует Python-помощник; убираем хвосты
        // предыдущих Python-установок, чтобы они не путали и не копились.
        let tools = p.plasmoid.join("contents/tools");
        let _ = fs::remove_dir_all(tools.join("__pycache__"));
        let _ = fs::remove_file(tools.join("yandex_rclone_platform.py"));
        let _ = fs::remove_file(p.bin.join("yandex_rclone_platform.py"));
    } else if !cfg!(windows) && !cfg!(target_os = "macos") {
        log_line(args, "! в payload нет plasmoid — виджет не установлен");
    }
    if workdir.join("ui").is_dir() {
        copy_dir_all(&workdir.join("ui"), &p.share.join("ui"))?;
    }
    if workdir.join("doc/README.md").exists() {
        let _ = fs::copy(workdir.join("doc/README.md"), p.config.join("README.md"));
    }
    if !args.skip_rclone {
        let rclone_name = if cfg!(windows) {
            "rclone.exe"
        } else {
            "rclone"
        };
        let rclone_src = workdir.join(rclone_name);
        let target = p.bin.join(rclone_name);
        if rclone_src.exists() && !same_file(&rclone_src, &target) {
            copy_file(&rclone_src, &target)?;
            set_mode(&target, 0o755);
        }
    }

    write_unit(args, workdir, &p)?;
    #[cfg(target_os = "macos")]
    write_macos_app(&p, version)?;
    write_servicemenu(args, workdir, &p)?;
    write_desktop(args, workdir, &p, version)?;
    if preserve {
        // config.json при обновлении сохраняется байт-в-байт: путь к файлу,
        // папки, интервал, конфликты, excludes и интеграции не меняются.
        if !p.config.join("config.json").exists() {
            write_config(args, &p, &local_root, &folders, version)?;
        }
    } else {
        write_config(args, &p, &local_root, &folders, version)?;
    }
    prune_config_backups(&p.config, 3);

    let installed = json!({
        "version": version,
        "installedAt": now_iso(),
        "payloadSha256": args.payload_sha,
        "prefix": prefix,
        "app": "yandex-rclone",
    });
    write_json(&p.installed, &installed)?;
    let _ = fs::write(&p.version_file, format!("{version}\n"));
    // Каждая переустановка складывает старые бинари в backup/install-*.
    // Без чистки каталог растёт на 11–26 МБ за обновление.
    prune_backups(&p.backup, 3);

    enable_services(args, prefix)?;
    log_line(
        args,
        &format!(
            "✓ файлы установлены (резервная копия: {})",
            backup.display()
        ),
    );

    let panel_added = args.panel_widget != "off" && !cfg!(target_os = "macos") && !cfg!(windows);
    if args.json {
        emit(
            "done",
            json!({
                "ok": true,
                "localRoot": local_root.to_string_lossy(),
                "folders": folders,
                "panelAdded": panel_added,
            }),
        );
    } else {
        println!(
            "Готово. Локальная папка: {}, папок: {}",
            local_root.display(),
            folders.len()
        );
    }
    Ok(())
}

fn read_folders(args: &Args) -> Result<Vec<String>> {
    if !args.folders_file.is_empty() {
        let text = fs::read_to_string(&args.folders_file).context("не читается список папок")?;
        return Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect());
    }
    Ok(args
        .folders
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToString::to_string)
        .collect())
}

fn normalize_folders(folders: &[String]) -> Vec<String> {
    let mut set: Vec<String> = folders
        .iter()
        .map(|folder| folder.trim().trim_matches('/').to_string())
        .filter(|folder| !folder.is_empty())
        .collect();
    set.sort();
    set.dedup();
    set.sort_by_key(|folder| (folder.matches('/').count(), folder.clone()));
    let mut result: Vec<String> = Vec::new();
    for folder in set {
        if !result
            .iter()
            .any(|parent| folder == *parent || folder.starts_with(&format!("{parent}/")))
        {
            result.push(folder);
        }
    }
    result
}

fn write_config(
    args: &Args,
    p: &Paths,
    local_root: &Path,
    folders: &[String],
    _version: &str,
) -> Result<()> {
    step(args, "Запись настроек");
    fs::create_dir_all(&p.config)?;
    let config_path = p.config.join("config.json");
    if args.clean_config {
        let _ = fs::remove_file(&config_path);
        let _ = fs::remove_dir_all(p.state.join("bisync"));
        let _ = fs::remove_dir_all(p.state.join("first-run"));
        log_line(
            args,
            "чистая установка: старые настройки синхронизации удалены",
        );
    }
    if config_path.exists() {
        let stamp = now_iso()
            .replace(':', "-")
            .replace('+', "-")
            .replace('T', "-");
        let _ = fs::copy(
            &config_path,
            p.config.join(format!("config.json.bak-{stamp}")),
        );
    }
    let mut config: Map<String, Value> = Map::new();
    for (key, value) in [
        ("remote", json!(REMOTE)),
        ("remoteRoot", json!("")),
        ("localRoot", json!(local_root.to_string_lossy())),
        ("requireMount", json!(args.mount_point)),
        ("folders", json!(folders)),
        ("intervalSeconds", json!(interval_seconds(args))),
        ("bwlimit", json!("")),
        ("conflictResolve", json!(conflict(args).0)),
        ("conflictLoser", json!(conflict(args).1)),
        ("conflictSuffix", json!("conflict")),
        ("maxDelete", json!(50)),
        ("maxDeleteSize", json!("1G")),
        ("maxLock", json!("2m")),
        ("transfers", json!(2)),
        ("checkers", json!(2)),
        ("tpslimit", json!(8)),
        ("modifyWindow", json!("2s")),
        ("trackRenames", json!(true)),
        ("trackRenamesStrategy", json!("modtime")),
        ("watch", json!(true)),
        ("watchDebounceMs", json!(3000)),
        ("watchCooldownSeconds", json!(120)),
        ("updateAutoCheck", json!(true)),
        ("createEmptyDirs", json!(true)),
        ("deleteEmptyFolders", json!(false)),
        ("skipAfterFailures", json!(3)),
        ("excludes", json!(default_excludes())),
        (
            "notify",
            json!({"done": true, "errors": true, "conflicts": true}),
        ),
    ] {
        config.insert(key.to_string(), value);
    }
    if let Value::Object(old) = read_json(&config_path) {
        for (key, value) in old {
            config.insert(key, value);
        }
    }
    config.insert("localRoot".into(), json!(local_root.to_string_lossy()));
    config.insert("requireMount".into(), json!(args.mount_point));
    config.insert("folders".into(), json!(folders));
    config.insert("intervalSeconds".into(), json!(interval_seconds(args)));
    config.insert("conflictResolve".into(), json!(conflict(args).0));
    config.insert("conflictLoser".into(), json!(conflict(args).1));
    config.insert(
        "integration".into(),
        json!({
            "autostart": args.autostart.clone(),
            "panelWidget": if cfg!(windows) { "off" } else { args.panel_widget.as_str() },
            "dolphin": args.dolphin.clone(),
            "desktopShortcut": args.desktop_shortcut,
        }),
    );
    write_json(&config_path, &Value::Object(config))?;
    set_mode(&config_path, 0o600);
    Ok(())
}

fn interval_seconds(args: &Args) -> i64 {
    let minutes = args.interval.parse::<i64>().unwrap_or(30).max(1);
    minutes * 60
}

fn conflict(args: &Args) -> (String, String) {
    // --conflict-loser позволяет CLI-обновлению сохранить выбор,
    // сделанный в настройках виджета (например, pathname).
    let loser = if args.conflict_loser.is_empty() {
        "pathname".to_string()
    } else {
        args.conflict_loser.clone()
    };
    // По умолчанию не разрешаем конфликт автоматически: обе версии
    // сохраняются рядом, решение принимает пользователь.
    let resolve = match args.conflict.as_str() {
        "" | "none" => "none",
        value @ ("newer" | "older" | "larger" | "smaller" | "path1" | "path2") => value,
        _ => "none",
    };
    (resolve.to_string(), loser)
}

fn default_excludes() -> Vec<String> {
    [
        "~$*",
        ".~lock.*",
        "*.tmp",
        ".goutputstream-*",
        ".DS_Store",
        "desktop.ini",
        // Каталог Git не синхронизируем: конфликты внутри .git портят репозиторий.
        ".git/**",
        "**/.git/**",
        "**/node_modules/**",
        "**/.deps/**",
        "**/.deps-macos/**",
        "**/__pycache__/**",
        "**/*.pyc",
        "**/.venv*/**",
        "**/venv/**",
        "**/tmp-tcc/**",
        "**/target/**",
        "**/dist/**",
        "**/build/**",
        "**/_toolchain/**",
        "**/.pnpm-store/**",
    ]
    .iter()
    .map(|item| item.to_string())
    .collect()
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Создаёт ~/Applications/yandex-rclone.app: иконку в Applications/Launchpad,
/// которая открывает панель управления (а не мастер первой установки).
#[cfg(target_os = "macos")]
fn write_macos_app(p: &Paths, version: &str) -> Result<()> {
    let app = &p.mac_app;
    // Совместимость с прежним именем из ранних сборок.
    let legacy = p.prefix.join("Applications").join("Яндекс.Диск.app");
    if legacy.exists() && legacy != *app {
        let _ = fs::remove_dir_all(&legacy);
    }
    if app.exists() {
        let _ = fs::remove_dir_all(app);
    }
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    fs::create_dir_all(&macos)?;
    fs::create_dir_all(&resources)?;

    let tray_plist = paths::launch_agent_tray_path();
    let launcher = format!(
        "#!/bin/sh\nBIN={}\n\
launchctl bootstrap \"gui/$(id -u)\" {} >/dev/null 2>&1 || true\n\
launchctl bootstrap \"gui/$(id -u)\" {} >/dev/null 2>&1 || true\n\
launchctl kickstart \"gui/$(id -u)/com.yandex.rclone\" >/dev/null 2>&1 || true\n\
launchctl kickstart \"gui/$(id -u)/com.yandex.rclone.tray\" >/dev/null 2>&1 || true\n\
exec \"$BIN/yandex-rclone-installer-gui\" --panel \"$@\"\n",
        sh_quote(&p.bin.to_string_lossy()),
        sh_quote(&p.unit.to_string_lossy()),
        sh_quote(&tray_plist.to_string_lossy())
    );
    let launcher_path = macos.join("launcher");
    fs::write(&launcher_path, launcher)?;
    set_mode(&launcher_path, 0o755);

    let icon_src = p.icons.join("AppIcon.icns");
    let has_icon = icon_src.exists();
    if has_icon {
        let _ = fs::copy(&icon_src, resources.join("AppIcon.icns"));
    }
    let icon_key = if has_icon {
        "    <key>CFBundleIconFile</key>\n    <string>AppIcon</string>\n"
    } else {
        ""
    };
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
    <key>CFBundleExecutable</key>\n    <string>launcher</string>\n\
    <key>CFBundleIdentifier</key>\n    <string>com.yandex.rclone.panel</string>\n\
    <key>CFBundleName</key>\n    <string>yandex-rclone</string>\n\
    <key>CFBundleDisplayName</key>\n    <string>yandex-rclone</string>\n\
    <key>CFBundlePackageType</key>\n    <string>APPL</string>\n\
    <key>CFBundleInfoDictionaryVersion</key>\n    <string>6.0</string>\n\
    <key>CFBundleShortVersionString</key>\n    <string>{version}</string>\n\
    <key>CFBundleVersion</key>\n    <string>{version}</string>\n\
{icon_key}\
    <key>LSMinimumSystemVersion</key>\n    <string>13.0</string>\n\
    <key>LSApplicationCategoryType</key>\n    <string>public.app-category.utilities</string>\n\
    <key>NSHighResolutionCapable</key>\n    <true/>\n\
</dict>\n</plist>\n"
    );
    let plist_path = contents.join("Info.plist");
    fs::write(&plist_path, plist)?;
    set_mode(&plist_path, 0o644);
    Ok(())
}

fn write_unit(_args: &Args, workdir: &Path, p: &Paths) -> Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    if cfg!(target_os = "macos") {
        let sync = p.bin.join("yandex-rclone-sync");
        let log = p.state.join("logs/sync.log");
        if let Some(parent) = log.parent() {
            fs::create_dir_all(parent)?;
        }
        if let Some(parent) = p.unit.parent() {
            fs::create_dir_all(parent)?;
        }
        let xml = |value: &str| {
            value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
    <key>Label</key><string>com.yandex.rclone</string>\n\
    <key>ProgramArguments</key><array><string>{}</string></array>\n\
    <key>RunAtLoad</key><true/>\n\
    <key>KeepAlive</key><true/>\n\
    <key>ThrottleInterval</key><integer>10</integer>\n\
    <key>ProcessType</key><string>Background</string>\n\
    <key>StandardOutPath</key><string>{}</string>\n\
    <key>StandardErrorPath</key><string>{}</string>\n\
    <key>EnvironmentVariables</key><dict>\n\
        <key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>\n\
    </dict>\n</dict>\n</plist>\n",
            xml(&sync.to_string_lossy()),
            xml(&log.to_string_lossy()),
            xml(&log.to_string_lossy())
        );
        fs::write(&p.unit, plist)?;
        set_mode(&p.unit, 0o644);

        // Menu-bar трей (Rust) отдельным LaunchAgent.
        let tray = p.bin.join("yandex-rclone-tray");
        let tray_log = p.state.join("logs/tray.log");
        if let Some(parent) = tray_log.parent() {
            fs::create_dir_all(parent)?;
        }
        let tray_plist = paths::launch_agent_tray_path();
        if let Some(parent) = tray_plist.parent() {
            fs::create_dir_all(parent)?;
        }
        let tray_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
    <key>Label</key><string>com.yandex.rclone.tray</string>\n\
    <key>ProgramArguments</key><array><string>{}</string></array>\n\
    <key>RunAtLoad</key><true/>\n\
    <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n\
    <key>ProcessType</key><string>Interactive</string>\n\
    <key>StandardOutPath</key><string>{}</string>\n\
    <key>StandardErrorPath</key><string>{}</string>\n\
    <key>EnvironmentVariables</key><dict>\n\
        <key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>\n\
    </dict>\n</dict>\n</plist>\n",
            xml(&tray.to_string_lossy()),
            xml(&tray_log.to_string_lossy()),
            xml(&tray_log.to_string_lossy())
        );
        fs::write(&tray_plist, tray_xml)?;
        set_mode(&tray_plist, 0o644);
        return Ok(());
    }
    let template_path = workdir.join("templates/yandex-rclone-sync.service.in");
    let text = if template_path.exists() {
        let text = fs::read_to_string(&template_path)?;
        text.replace("@PYTHON@ ", "")
            .replace("@PYTHON@", "")
            // Rust-версии переменная Python не нужна.
            .replace("Environment=PYTHONUNBUFFERED=1\n", "")
    } else {
        format!(
            "[Unit]\nDescription=Yandex.Disk two-way sync via rclone bisync\nAfter=network-online.target\n\n\
             [Service]\nType=simple\nExecStart={}/.local/bin/yandex-rclone-sync\nRestart=on-failure\nRestartSec=10\nNice=10\nIOSchedulingClass=idle\nCPUWeight=50\nIOWeight=50\n\n\
             [Install]\nWantedBy=default.target\n",
            p.prefix.display()
        )
    };
    fs::create_dir_all(p.unit.parent().unwrap())?;
    fs::write(&p.unit, text)?;
    set_mode(&p.unit, 0o644);
    Ok(())
}

fn write_servicemenu(args: &Args, workdir: &Path, p: &Paths) -> Result<()> {
    if cfg!(target_os = "macos") {
        let menu = p.bin.join("yandex-rclone-menu");
        if args.dolphin == "off" {
            let _ = platform::finder_quick_action(false, &menu);
        } else {
            match platform::finder_quick_action(true, &menu) {
                Ok(()) => log_line(args, "Finder Quick Action установлен"),
                Err(err) => log_line(args, &format!("! Finder Quick Action: {err}")),
            }
        }
        return Ok(());
    }
    if cfg!(windows) {
        return Ok(());
    }
    if args.dolphin == "off" {
        let _ = fs::remove_file(&p.servicemenu);
        let _ = fs::remove_file(p.share.join("servicemenus/yandex-rclone-link.desktop"));
        return Ok(());
    }
    let template_path = workdir.join("templates/yandex-rclone-link.desktop.in");
    let text = if template_path.exists() {
        fs::read_to_string(&template_path)?.replace("@PREFIX@", &p.prefix.to_string_lossy())
    } else {
        log_line(args, "! нет шаблона servicemenu");
        return Ok(());
    };
    fs::create_dir_all(p.servicemenu.parent().unwrap())?;
    fs::write(&p.servicemenu, &text)?;
    // KDE разрешает запуск пункта контекстного меню только из стандартных
    // каталогов приложений. Для ~/.local/share/kio/servicemenus файл обязан
    // быть исполняемым, иначе KIO отказывает с сообщением
    // «У вас нет доступа для запуска этого файла» и команда не запускается.
    set_mode(&p.servicemenu, 0o755);
    // Копия для переключателя «Пункт в меню Dolphin» в настройках виджета
    // (yandex-rclone-control link-menu on/off) — исходник для повторной установки.
    let store = p.share.join("servicemenus");
    fs::create_dir_all(&store)?;
    let stored = store.join("yandex-rclone-link.desktop");
    fs::write(&stored, &text)?;
    set_mode(&stored, 0o755);
    Ok(())
}

fn write_desktop(args: &Args, workdir: &Path, p: &Paths, _version: &str) -> Result<()> {
    if cfg!(windows) || cfg!(target_os = "macos") {
        return Ok(());
    }
    // Пункт «Яндекс.Диск» в меню приложений ставим всегда: desktop_shortcut
    // относится только к ярлыку на рабочем столе (Windows), а не к меню.
    // Раньше при выключенной галочке файл меню удалялся.
    let template_path = workdir.join("templates/yandex-rclone.desktop.in");
    if template_path.exists() {
        let text = fs::read_to_string(&template_path)?
            .replace("@PYTHON@ ", "")
            .replace("@PYTHON@", "")
            .replace("@PREFIX@", &p.prefix.to_string_lossy());
        fs::create_dir_all(p.applications.parent().unwrap())?;
        fs::write(&p.applications, text)?;
    } else {
        log_line(args, "! нет шаблона пункта меню приложений");
    }
    Ok(())
}

fn enable_services(args: &Args, prefix: &str) -> Result<()> {
    if args.skip_service {
        log_line(args, "служба не активирована (skip-service)");
        return Ok(());
    }
    if cfg!(windows) {
        let p = Paths::new(prefix);
        let sync = p.bin.join("yandex-rclone-sync.exe");
        let tray = p.bin.join("yandex-rclone-tray.exe");
        if args.autostart != "off" {
            match platform::autostart(&sync, true) {
                Ok(()) => log_line(args, "автозапуск включён (реестр Run)"),
                Err(err) => log_line(args, &format!("! автозапуск: {err}")),
            }
            match platform::tray_autostart(&tray, true) {
                Ok(()) => log_line(args, "автозапуск индикатора включён (реестр Run)"),
                Err(err) => log_line(args, &format!("! автозапуск индикатора: {err}")),
            }
        } else {
            let _ = platform::autostart(&sync, false);
            let _ = platform::tray_autostart(&tray, false);
            log_line(args, "автозапуск отключён");
        }

        let menu = p.bin.join("yandex-rclone-menu.exe");
        if args.dolphin != "off" {
            match platform::context_menu(&menu, true) {
                Ok(()) => log_line(args, "пункт контекстного меню включён"),
                Err(err) => log_line(args, &format!("! контекстное меню: {err}")),
            }
        } else {
            let _ = platform::context_menu(&menu, false);
        }

        if sync.exists() {
            let _ = platform::spawn_detached(&sync, &[]);
        }
        if tray.exists() {
            let _ = platform::spawn_detached(&tray, &[]);
        }
        if args.desktop_shortcut {
            create_desktop_shortcut(&tray);
        }
        return Ok(());
    }
    if !is_home(prefix) {
        log_line(args, "служба не активирована (тестовый prefix)");
        return Ok(());
    }
    if cfg!(target_os = "macos") {
        let p = Paths::new(prefix);
        // Rust-версия пока без menu-bar трея: убираем старый Python-трей,
        // если приложение ставили поверх Python-сборки.
        // Старый Python-трей (rumps) больше не нужен.
        let _ = fs::remove_file(p.bin.join("yandex-rclone-tray-macos"));
        let tray_plist = paths::launch_agent_tray_path();
        if args.autostart != "off" {
            for plist in [&p.unit, &tray_plist] {
                let _ = Command::new("launchctl")
                    .args(["unload", "-w"])
                    .arg(plist)
                    .status();
                let _ = Command::new("launchctl")
                    .args(["load", "-w"])
                    .arg(plist)
                    .status();
            }
            log_line(
                args,
                &format!(
                    "LaunchAgent загружены: {}, {}",
                    p.unit.display(),
                    tray_plist.display()
                ),
            );
        } else {
            for plist in [&p.unit, &tray_plist] {
                let _ = Command::new("launchctl")
                    .args(["unload", "-w"])
                    .arg(plist)
                    .status();
            }
            log_line(args, "автозапуск отключён (LaunchAgent не загружен)");
        }
        return Ok(());
    }
    if have("systemctl") {
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        if args.autostart != "off" {
            let _ = Command::new("systemctl")
                .args(["--user", "enable", "yandex-rclone-sync.service"])
                .status();
            // Без linger пользовательская служба стартует только после входа
            // в сессию; с ним синхронизация работает сразу после загрузки.
            if have("loginctl") {
                let user = std::env::var("USER")
                    .or_else(|_| std::env::var("LOGNAME"))
                    .unwrap_or_default();
                if !user.is_empty() {
                    let ok = Command::new("loginctl")
                        .args(["enable-linger", &user])
                        .status()
                        .map(|status| status.success())
                        .unwrap_or(false);
                    if ok {
                        log_line(args, "автозапуск при загрузке включён (linger)");
                    } else {
                        log_line(
                            args,
                            "! linger не включён — синхронизация запустится после входа в сессию",
                        );
                    }
                }
            }
        }
        let _ = Command::new("systemctl")
            .args(["--user", "restart", "yandex-rclone-sync.service"])
            .status();
    }
    // Трей нужен как индикатор, только если плазмоид отключён: иначе на
    // панели будет два одинаковых значка.
    let p = Paths::new(prefix);
    let tray = p.bin.join("yandex-rclone-tray");
    let tray_desktop = tray_autostart_path(prefix);
    if args.autostart != "off" && args.panel_widget == "off" && tray.exists() {
        if let Some(parent) = tray_desktop.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Яндекс.Диск (трей)\n\
             Exec={}\nIcon=yandex-rclone\nTerminal=false\n\
             X-GNOME-Autostart-enabled=true\nOnlyShowIn=KDE;\n",
            tray.display()
        );
        fs::write(&tray_desktop, text)?;
        set_mode(&tray_desktop, 0o644);
        if !process_running(&tray) {
            let _ = platform::spawn_detached(&tray, &[]);
        }
        log_line(args, "трей добавлен в автозапуск");
    } else {
        let _ = fs::remove_file(&tray_desktop);
    }
    if args.panel_widget != "off" && is_kde() && have("busctl") {
        let script = "var added = 0; var exists = 0; \
for (var i = 0; i < panelIds.length; i++) { var p = panelById(panelIds[i]); if (!p) continue; \
for (var j = 0; j < p.widgetIds.length; j++) { var w = p.widgetById(p.widgetIds[j]); \
if (w && w.type === '__ID__') { exists++; } } } \
if (exists === 0) { for (var k = 0; k < panelIds.length; k++) { var q = panelById(panelIds[k]); \
if (!q) continue; var nw = q.addWidget('__ID__'); if (nw) { added++; break; } } } \
print('added=' + added + ' exists=' + exists);"
            .replace("__ID__", PLASMOID_ID);
        let _ = Command::new("busctl")
            .args([
                "--user",
                "call",
                "org.kde.plasmashell",
                "/PlasmaShell",
                "org.kde.PlasmaShell",
                "evaluateScript",
                "s",
                &script,
            ])
            .status();
    }
    if args.dolphin != "off" && is_home(prefix) && have("kbuildsycoca6") {
        let _ = Command::new("kbuildsycoca6").status();
    }
    Ok(())
}

// ---------- uninstall ----------

fn stage_uninstall(args: &Args, prefix: &str) -> Result<()> {
    let p = Paths::new(prefix);
    step(args, "Удаление программы");
    if cfg!(windows) {
        if !args.skip_service {
            kill_running_processes();
            let _ = platform::autostart(&p.bin.join("yandex-rclone-sync.exe"), false);
            let _ = platform::tray_autostart(&p.bin.join("yandex-rclone-tray.exe"), false);
            let menu = p.bin.join("yandex-rclone-menu.exe");
            let _ = platform::context_menu(&menu, false);
            remove_desktop_shortcut();
        }

        for name in [
            "yandex-rclone-sync",
            "yandex-rclone-tray",
            "yandex-rclone-setup-oauth",
            "yandex-rclone-setup-webdav",
            "yandex-rclone-link",
            "yandex-rclone-menu",
            "yandex-rclone-control",
            "yandex-rclone-installer",
            "yandex-rclone-installer-gui",
            "YandexDiskConfigurator",
            "rclone",
        ] {
            let _ = fs::remove_file(p.bin.join(format!("{name}.exe")));
        }
        let _ = fs::remove_dir_all(&p.icons);
        let _ = fs::remove_dir_all(p.share.join("ui"));
        let _ = fs::remove_file(&p.installed);
        let _ = fs::remove_file(&p.version_file);

        let purge = args.purge_data && !args.keep_data;
        if purge {
            let last_root = read_json(&p.config.join("config.json"))
                .get("localRoot")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let _ = fs::remove_dir_all(&p.config);
            let _ = fs::remove_dir_all(&p.state);
            if !last_root.is_empty() {
                let root = PathBuf::from(&last_root);
                if root != paths::home() && root.parent().is_some() {
                    let _ = fs::remove_dir_all(root);
                }
            }
            log_line(args, "✓ настройки, история и локальные копии удалены");
        } else {
            log_line(
                args,
                &format!("настройки сохранены: {}", p.config.display()),
            );
        }
        if args.json {
            emit("done", json!({"ok": true}));
        } else {
            println!("Программа удалена.");
        }
        return Ok(());
    }
    if cfg!(target_os = "macos") {
        if is_home(prefix) {
            let _ = Command::new("launchctl")
                .args(["unload", "-w"])
                .arg(&p.unit)
                .status();
            let tray_plist = paths::launch_agent_tray_path();
            let _ = Command::new("launchctl")
                .args(["unload", "-w"])
                .arg(&tray_plist)
                .status();
            let _ = fs::remove_file(&tray_plist);
            let _ = platform::finder_quick_action(false, &p.bin.join("yandex-rclone-menu"));
        }
        let _ = fs::remove_file(&p.unit);
        for name in [
            "yandex-rclone-sync",
            "yandex-rclone-tray",
            "yandex-rclone-setup-oauth",
            "yandex-rclone-setup-webdav",
            "yandex-rclone-link",
            "yandex-rclone-menu",
            "yandex-rclone-control",
            "yandex-rclone-settings",
            "yandex-rclone-installer",
            "yandex-rclone-installer-gui",
            "yandex-rclone-tray-macos",
            "rclone",
        ] {
            let _ = fs::remove_file(p.bin.join(name));
        }
        let _ = fs::remove_file(&p.installed);
        let _ = fs::remove_file(&p.version_file);
        let _ = fs::remove_dir_all(&p.mac_app);
        let _ = fs::remove_dir_all(p.prefix.join("Applications").join("Яндекс.Диск.app"));
        let _ = fs::remove_dir_all(&p.icons);
        let _ = fs::remove_dir_all(&p.plasmoid);
        let _ = fs::remove_dir_all(p.share.join("ui"));
        let _ = fs::remove_dir_all(p.share.join("servicemenus"));
        let _ = fs::remove_dir_all(&p.servicemenu);
        let _ = fs::remove_dir_all(&p.applications);
        let purge = args.purge_data && !args.keep_data;
        if purge {
            let last_root = read_json(&p.config.join("config.json"))
                .get("localRoot")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let _ = fs::remove_dir_all(&p.config);
            if !last_root.is_empty() {
                let root = PathBuf::from(&last_root);
                if root != paths::home() && root.parent().is_some() {
                    let _ = fs::remove_dir_all(root);
                }
            }
            log_line(args, "✓ настройки, история и локальные копии удалены");
        } else {
            log_line(
                args,
                &format!("настройки сохранены: {}", p.config.display()),
            );
        }
        if args.json {
            emit("done", json!({"ok": true}));
        } else {
            println!("Программа удалена.");
        }
        return Ok(());
    }
    if is_home(prefix) && have("systemctl") {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", "yandex-rclone-sync.service"])
            .status();
    }
    let _ = fs::remove_file(&p.unit);
    let _ = fs::remove_file(tray_autostart_path(prefix));
    for name in [
        "yandex-rclone-sync",
        "yandex-rclone-tray",
        "yandex-rclone-setup-oauth",
        "yandex-rclone-setup-webdav",
        "yandex-rclone-link",
        "yandex-rclone-menu",
        "yandex-rclone-control",
        "yandex-rclone-settings",
        "yandex-rclone-installer",
        "yandex-rclone-installer-gui",
        "yandex_rclone_platform.py",
    ] {
        let _ = fs::remove_file(p.bin.join(name));
    }
    let _ = fs::remove_file(&p.installed);
    let _ = fs::remove_file(&p.version_file);
    let _ = fs::remove_dir_all(p.share.join("ui"));
    let _ = fs::remove_dir_all(p.share.join("servicemenus"));
    let _ = fs::remove_dir_all(&p.plasmoid);
    let _ = fs::remove_file(&p.servicemenu);
    let _ = fs::remove_file(&p.applications);
    let _ = fs::remove_dir_all(&p.icons);

    let purge = args.purge_data && !args.keep_data;
    if purge {
        let last_root = read_json(&p.config.join("config.json"))
            .get("localRoot")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let _ = fs::remove_dir_all(&p.config);
        let _ = fs::remove_dir_all(&p.state);
        if !last_root.is_empty() {
            let root = PathBuf::from(&last_root);
            if root != paths::home() && root.parent().is_some() {
                let _ = fs::remove_dir_all(root);
            }
        }
        log_line(args, "✓ настройки, история и локальные копии удалены");
    } else {
        log_line(
            args,
            &format!("настройки сохранены: {}", p.config.display()),
        );
    }
    if args.json {
        emit("done", json!({"ok": true}));
    } else {
        println!("Программа удалена (rclone не удалялся).");
    }
    Ok(())
}

// ---------- helpers ----------

fn normalize_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(windows)]
fn create_desktop_shortcut(tray: &Path) {
    if !tray.exists() {
        return;
    }
    let target = tray.display().to_string().replace('\'', "''");
    let script = format!(
        "$w = New-Object -ComObject WScript.Shell; \
         $p = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Яндекс.Диск.lnk'; \
         $s = $w.CreateShortcut($p); \
         $s.TargetPath = '{target}'; \
         $s.WorkingDirectory = '{}'; \
         $s.Description = 'Яндекс.Диск'; \
         $s.Save()",
        tray.parent()
            .map(|path| path.display().to_string().replace('\'', "''"))
            .unwrap_or_default()
    );
    let _ = command_output(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &script],
    );
}

#[cfg(not(windows))]
fn create_desktop_shortcut(_tray: &Path) {}

#[cfg(not(windows))]
fn remove_desktop_shortcut() {}

#[cfg(windows)]
fn remove_desktop_shortcut() {
    let script = "$p = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Яндекс.Диск.lnk'; \
                  Remove-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue";
    let _ = command_output(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", script],
    );
}

fn copy_dir_all(source: &Path, target: &Path) -> Result<()> {
    // При обычной установке из Inno Setup payload и prefix — один каталог.
    // Копирование каталога (и файла) самого в себя на Windows падает
    // с os error 32 «файл занят другим процессом».
    if same_file(source, target) {
        return Ok(());
    }
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let destination = target.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_all(&entry.path(), &destination)?;
        } else if !same_file(&entry.path(), &destination) {
            copy_file(&entry.path(), &destination)?;
        }
    }
    Ok(())
}

/// Копирование файла с повторами на Windows: файл может быть занят ещё
/// не завершившимся процессом, антивирусом или индексатором.
fn copy_file(source: &Path, target: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let mut last = None;
        for attempt in 0..12u64 {
            match fs::copy(source, target) {
                Ok(_) => return Ok(()),
                Err(err) => {
                    last = Some(err);
                    std::thread::sleep(Duration::from_millis(200 + attempt * 100));
                }
            }
        }
        return Err(last
            .map(anyhow::Error::from)
            .unwrap_or_else(|| anyhow!("не удалось скопировать файл")))
        .with_context(|| format!("не удалось заменить {}", target.display()));
    }
    #[cfg(not(windows))]
    {
        // Пишем во временный файл и переименовываем: прямая перезапись
        // работающего бинарника (плазмоид опрашивает control каждые 2 с)
        // даёт ETXTBSY «Text file busy».
        let name = target
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        let tmp = target.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
        let _ = fs::remove_file(&tmp);
        if let Err(err) = fs::copy(source, &tmp) {
            let _ = fs::remove_file(&tmp);
            return Err(err)
                .with_context(|| format!("не удалось скопировать {}", source.display()));
        }
        if let Err(err) = fs::rename(&tmp, target) {
            let _ = fs::remove_file(&tmp);
            return Err(err).with_context(|| format!("не удалось заменить {}", target.display()));
        }
        Ok(())
    }
}

/// Гасит работающие sync и трей перед заменой/удалением файлов.
fn stop_existing(args: &Args, prefix: &str) {
    if !is_home(prefix) {
        return; // тестовый prefix: боевую службу не трогаем
    }
    if cfg!(windows) {
        if !args.skip_service {
            kill_running_processes();
        }
        return;
    }
    #[cfg(unix)]
    {
        // На Linux/macOS служба держит бинари запущенными: без остановки
        // замена файлов падает с «Text file busy (os error 26)».
        let _ = args;
        let _ = platform::service_control(&["stop", "yandex-rclone-sync.service"]);
        // Раньше здесь был `pkill -f "/yandex-rclone-tray"`: он мог убить
        // любой процесс, в чьей командной строке встречался этот путь
        // (например, оболочку или редактор). Сравниваем /proc/<pid>/exe.
        let bin = Paths::new(prefix).bin;
        for name in ["yandex-rclone-tray", "yandex-rclone-sync"] {
            kill_by_exe(&bin.join(name));
        }
        // Дать процессам завершиться, иначе файлы ещё заняты.
        std::thread::sleep(Duration::from_millis(400));
    }
}

fn kill_running_processes() {
    if !cfg!(windows) {
        return;
    }
    let _ = platform::service_control(&["stop", "yandex-rclone-sync.service"]);
    for name in ["yandex-rclone-sync.exe", "yandex-rclone-tray.exe"] {
        let _ = command_output("taskkill", &["/F", "/IM", name]);
    }
    // Дать Windows завершить процессы, иначе файлы ещё заняты.
    std::thread::sleep(Duration::from_millis(400));
}

/// Оставляет последние `keep` каталогов резервных копий установки,
/// остальные удаляет: иначе каждая переустановка добавляет 11–26 МБ.
fn prune_backups(backup_root: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(backup_root) else {
        return;
    };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("install-"))
        })
        .map(|path| {
            let time = fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (time, path)
        })
        .collect();
    // Сортируем по mtime: старые версии писали 20261127-…, новые — 2026-12-12-…,
    // поэтому лексикографический порядок не совпадает с хронологией.
    dirs.sort_by_key(|(time, _)| *time);
    if dirs.len() <= keep {
        return;
    }
    for (_, old) in &dirs[..dirs.len() - keep] {
        let _ = fs::remove_dir_all(old);
    }
}

/// Оставляет только последние N резервных копий config.json.bak-*.
fn prune_config_backups(config_dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(config_dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("config.json.bak-"))
        })
        .map(|path| {
            let time = fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (time, path)
        })
        .collect();
    files.sort_by_key(|(time, _)| *time);
    if files.len() <= keep {
        return;
    }
    for (_, old) in &files[..files.len() - keep] {
        let _ = fs::remove_file(old);
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut permissions = meta.permissions();
        permissions.set_mode(mode);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) {}
