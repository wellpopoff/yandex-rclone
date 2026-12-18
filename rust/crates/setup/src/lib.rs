use anyhow::{Context, Result};
use serde_json::Value;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use yandex_rclone_core::paths;
use yandex_rclone_core::platform;

pub fn rclone_path() -> String {
    platform::rclone_path()
}

pub fn have(program: &str) -> bool {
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

pub fn notify(text: &str) {
    platform::notify("Настройка доступа", text);
}

pub fn is_kde() -> bool {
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

pub fn run_rclone(args: &[String], timeout_secs: u64) -> Result<Output> {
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

pub fn last_error(output: &Output) -> String {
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

pub struct Verify {
    pub ok: bool,
    pub dirs: Vec<String>,
    pub hashes: String,
    pub error: String,
}

pub fn verify(remote: &str) -> Result<Verify> {
    let about = run_rclone(&["about".to_string(), format!("{remote}:")], 60)?;
    if !about.status.success() {
        return Ok(Verify {
            ok: false,
            dirs: Vec::new(),
            hashes: String::new(),
            error: last_error(&about),
        });
    }
    let listing = run_rclone(
        &[
            "lsf".to_string(),
            format!("{remote}:"),
            "--dirs-only".to_string(),
            "--max-depth".to_string(),
            "1".to_string(),
        ],
        60,
    )?;
    if !listing.status.success() {
        return Ok(Verify {
            ok: false,
            dirs: Vec::new(),
            hashes: String::new(),
            error: last_error(&listing),
        });
    }
    let dirs: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.trim_end_matches('/').to_string())
        .collect();
    if dirs.is_empty() {
        return Ok(Verify {
            ok: false,
            dirs,
            hashes: String::new(),
            error: "листинг пуст".to_string(),
        });
    }
    let features = run_rclone(
        &[
            "backend".to_string(),
            "features".to_string(),
            format!("{remote}:"),
        ],
        60,
    )?;
    let mut hashes = String::new();
    if features.status.success() {
        if let Ok(value) = serde_json::from_slice::<Value>(&features.stdout) {
            if let Some(list) = value.get("Hashes").and_then(Value::as_array) {
                hashes = list
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",");
            }
        }
    }
    Ok(Verify {
        ok: true,
        dirs,
        hashes,
        error: String::new(),
    })
}

pub fn backup_conf(conf: &Path, suffix: &str) -> Result<PathBuf> {
    let dir = paths::share_dir().join("backup");
    fs::create_dir_all(&dir)?;
    let backup = dir.join(format!("rclone.conf.{suffix}"));
    if conf.exists() {
        fs::copy(conf, &backup)?;
    }
    Ok(backup)
}

pub fn restore_conf(conf: &Path, backup: &Path) {
    if backup.exists() {
        let _ = fs::copy(backup, conf);
    }
}

#[cfg(unix)]
pub fn chmod600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
pub fn chmod600(_path: &Path) {}

pub fn ask_pair(
    title: &str,
    text: &str,
    first_label: &str,
    second_label: &str,
    secret_second: bool,
) -> Option<(String, String)> {
    if cfg!(windows) {
        if let (Some(first), Some(second)) = (
            platform::ask_text(title, text, false),
            platform::ask_text(second_label, second_label, secret_second),
        ) {
            return Some((first, second));
        }
        return ask_terminal(text, first_label, second_label, secret_second);
    }
    let order: Vec<&str> = if is_kde() {
        vec!["kdialog", "zenity"]
    } else {
        vec!["zenity", "kdialog"]
    };
    for program in order {
        if !have(program) {
            continue;
        }
        let result = if program == "kdialog" {
            ask_kdialog(title, text, first_label, second_label, secret_second)
        } else {
            ask_zenity(title, text, first_label, second_label, secret_second)
        };
        if let Some(pair) = result {
            return Some(pair);
        }
    }
    ask_terminal(text, first_label, second_label, secret_second)
}

fn ask_kdialog(
    title: &str,
    text: &str,
    _first_label: &str,
    second_label: &str,
    secret_second: bool,
) -> Option<(String, String)> {
    let first = Command::new("kdialog")
        .args(["--title", title, "--inputbox", text])
        .output()
        .ok()?;
    if !first.status.success() {
        return None;
    }
    let first_value = String::from_utf8_lossy(&first.stdout).trim().to_string();
    if first_value.is_empty() {
        return None;
    }
    let second = if secret_second {
        Command::new("kdialog")
            .args(["--title", second_label, "--password", second_label])
            .output()
    } else {
        Command::new("kdialog")
            .args(["--title", second_label, "--inputbox", second_label])
            .output()
    }
    .ok()?;
    if !second.status.success() {
        return None;
    }
    let second_value = String::from_utf8_lossy(&second.stdout).trim().to_string();
    if second_value.is_empty() {
        return None;
    }
    Some((first_value, second_value))
}

fn ask_zenity(
    title: &str,
    text: &str,
    first_label: &str,
    second_label: &str,
    secret_second: bool,
) -> Option<(String, String)> {
    let second_arg = if secret_second {
        format!("--add-password={second_label}")
    } else {
        format!("--add-entry={second_label}")
    };
    let output = Command::new("zenity")
        .args([
            "--forms",
            &format!("--title={title}"),
            &format!("--text={text}"),
            &format!("--add-entry={first_label}"),
            &second_arg,
            "--separator=|",
            "--width=560",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let mut parts = text.splitn(2, '|');
    let first = parts.next()?.trim().to_string();
    let second = parts.next()?.trim().to_string();
    if first.is_empty() || second.is_empty() {
        return None;
    }
    Some((first, second))
}

fn ask_terminal(
    text: &str,
    first_label: &str,
    second_label: &str,
    secret_second: bool,
) -> Option<(String, String)> {
    println!("{text}");
    print!("{first_label}: ");
    io::stdout().flush().ok();
    let mut first = String::new();
    io::stdin().read_line(&mut first).ok()?;
    let first = first.trim().to_string();
    if first.is_empty() {
        return None;
    }
    let second = if secret_second {
        read_password(&format!("{second_label}: "))?
    } else {
        print!("{second_label}: ");
        io::stdout().flush().ok();
        let mut value = String::new();
        io::stdin().read_line(&mut value).ok()?;
        value.trim().to_string()
    };
    if second.is_empty() {
        return None;
    }
    Some((first, second))
}

fn read_password(prompt: &str) -> Option<String> {
    #[cfg(unix)]
    {
        let _ = Command::new("stty").arg("-echo").status();
    }
    print!("{prompt}");
    io::stdout().flush().ok();
    let mut line = String::new();
    io::stdin().read_line(&mut line).ok()?;
    #[cfg(unix)]
    {
        let _ = Command::new("stty").arg("echo").status();
        println!();
    }
    Some(line.trim().to_string())
}
