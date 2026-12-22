use fs2::FileExt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
#[cfg(not(windows))]
use std::time::{Duration, Instant};

use crate::paths;

/// Эксклюзивная блокировка файла (flock на Unix, LockFile на Windows).
pub struct FileLock {
    file: Option<File>,
}

impl Default for FileLock {
    fn default() -> Self {
        Self::new()
    }
}

impl FileLock {
    pub fn new() -> Self {
        Self { file: None }
    }

    pub fn acquire(&mut self, path: &Path) -> io::Result<bool> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock_exclusive() {
            Ok(()) => {
                self.file = Some(file);
                Ok(true)
            }
            // На Windows fs2 возвращает ERROR_LOCK_VIOLATION (33) с
            // ErrorKind::Uncategorized, а не WouldBlock.
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || (cfg!(windows) && err.raw_os_error() == Some(33)) =>
            {
                Ok(false)
            }
            Err(err) => Err(err),
        }
    }

    pub fn release(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.unlock();
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        self.release();
    }
}

/// Тип ФС. Windows → ntfs (имена с ':' там недопустимы).
pub fn local_fs_type(path: &Path) -> String {
    if cfg!(windows) {
        return "ntfs".to_string();
    }
    if !cfg!(target_os = "linux") {
        return String::new();
    }
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let Ok(text) = fs::read_to_string("/proc/mounts") else {
        return String::new();
    };
    let mut best_mount = String::new();
    let mut best_type = String::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        let mount = fields[1].replace("\\040", " ");
        if target.starts_with(&mount) && mount.len() >= best_mount.len() {
            best_mount = mount;
            best_type = fields[2].to_string();
        }
    }
    best_type.to_lowercase()
}

pub fn mountpoint(path: &Path) -> bool {
    if cfg!(windows) {
        // Для Windows достаточно, чтобы путь существовал (диск/том доступен).
        return path.exists();
    }
    if cfg!(target_os = "macos") {
        let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if target == Path::new("/") {
            return true;
        }
        let parent = target.parent().unwrap_or_else(|| Path::new("/"));
        let device = |value: &Path| {
            Command::new("stat")
                .args(["-f", "%d"])
                .arg(value)
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        };
        return match (device(&target), device(parent)) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        };
    }
    Command::new("mountpoint")
        .arg("-q")
        .arg(path)
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[allow(unreachable_code)]
pub fn notify(title: &str, body: &str) {
    if cfg!(target_os = "macos") {
        let body_json = serde_json::to_string(body).unwrap_or_else(|_| "\"\"".into());
        let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"\"".into());
        let script = format!("display notification {body_json} with title {title_json}");
        let _ = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        return;
    }
    #[cfg(windows)]
    {
        let quote = |text: &str| format!("'{}'", text.replace('\'', "''"));
        let script = format!(
            "if (Get-Command New-BurntToastNotification -ErrorAction SilentlyContinue) \
             {{ New-BurntToastNotification -Text {},{} }}",
            quote(title),
            quote(body)
        );
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-Command", &script]);
        windows::no_window(&mut command);
        if command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
        {
            return;
        }
        let mut command = Command::new("msg");
        command.args(["*", &format!("{title}: {body}")]);
        windows::no_window(&mut command);
        let _ = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        return;
    }
    let _ = Command::new("notify-send")
        .args(["-a", "Яндекс.Диск", "-i", "folder-cloud", title, body])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;

    let commands: Vec<Vec<&str>> = if cfg!(target_os = "macos") {
        vec![vec!["pbcopy"]]
    } else if cfg!(windows) {
        vec![vec![
            "powershell",
            "-NoProfile",
            "-Command",
            "$input | Set-Clipboard",
        ]]
    } else {
        let mut list = Vec::new();
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            list.push(vec!["wl-copy"]);
        }
        list.push(vec!["xclip", "-selection", "clipboard"]);
        list.push(vec!["xsel", "--clipboard", "--input"]);
        list
    };
    for command in commands {
        let mut process = Command::new(command[0]);
        process
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        windows::no_window(&mut process);
        let Ok(mut child) = process.spawn() else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        if let Ok(status) = child.wait() {
            if status.success() {
                return true;
            }
        }
    }
    false
}

/// Читает текст из системного буфера обмена (для кнопок «Вставить»).
pub fn paste_from_clipboard() -> Option<String> {
    let commands: Vec<Vec<&str>> = if cfg!(target_os = "macos") {
        vec![vec!["pbpaste"]]
    } else if cfg!(windows) {
        vec![vec![
            "powershell",
            "-NoProfile",
            "-Command",
            "Get-Clipboard -Raw",
        ]]
    } else {
        let mut list = Vec::new();
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            list.push(vec!["wl-paste", "--no-newline"]);
        }
        list.push(vec!["xclip", "-selection", "clipboard", "-o"]);
        list.push(vec!["xsel", "--clipboard", "--output"]);
        list
    };
    for command in commands {
        let mut process = Command::new(command[0]);
        process
            .args(&command[1..])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        windows::no_window(&mut process);
        let Ok(output) = process.output() else {
            continue;
        };
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

#[allow(unreachable_code)]
pub fn open_path(target: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", ""]).arg(target);
        windows::no_window(&mut command);
        return command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    }
    if cfg!(target_os = "macos") {
        return Command::new("open").arg(target).spawn().is_ok();
    }
    for (program, args) in [("xdg-open", vec![]), ("gio", vec!["open"])] {
        if Command::new(program)
            .args(args)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return true;
        }
    }
    false
}

/// Результат операции со службой (единый для systemctl/launchctl/реестра).
#[derive(Debug, Clone, Default)]
pub struct ServiceResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl ServiceResult {
    pub fn ok(stdout: impl Into<String>) -> Self {
        Self {
            success: true,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            success: false,
            stdout: String::new(),
            stderr: message,
        }
    }

    pub fn active(&self) -> bool {
        self.stdout.trim() == "active"
    }

    pub fn enabled(&self) -> bool {
        self.stdout.trim() == "enabled"
    }
}

impl From<Output> for ServiceResult {
    fn from(output: Output) -> Self {
        Self {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

/// Совместимый интерфейс управления службой:
/// systemctl (Linux) / launchctl (macOS) / pid-файл + реестр (Windows).
#[allow(unreachable_code)]
pub fn service_control(args: &[&str]) -> Option<ServiceResult> {
    #[cfg(windows)]
    {
        return windows::service(args);
    }
    #[cfg(not(windows))]
    if cfg!(target_os = "linux") {
        return Command::new("systemctl")
            .arg("--user")
            .args(args)
            .output()
            .ok()
            .map(ServiceResult::from);
    }
    if cfg!(target_os = "macos") {
        let plist = paths::launch_agent_path();
        let plist = plist.to_string_lossy().replace('\'', "'\\''");
        let action = args.first().copied().unwrap_or("");
        let script = match action {
            "is-active" => Some(
                "launchctl print \"gui/$(id -u)/com.yandex.rclone\" 2>/dev/null | grep -q 'state = running' && echo active || echo inactive"
                    .to_string(),
            ),
            "is-enabled" => Some(format!(
                "test -f '{plist}' && ! launchctl print-disabled \"gui/$(id -u)\" 2>/dev/null | grep -q '\"com.yandex.rclone\" => true' && echo enabled || echo disabled"
            )),
            "restart" => Some(format!(
                "launchctl unload -w '{plist}' >/dev/null 2>&1; launchctl load -w '{plist}'"
            )),
            "start" | "enable" => Some(format!("launchctl load -w '{plist}'")),
            "stop" | "disable" => Some(format!("launchctl unload -w '{plist}'")),
            _ => None,
        };
        if let Some(script) = script {
            return Command::new("sh")
                .arg("-c")
                .arg(script)
                .output()
                .ok()
                .map(ServiceResult::from);
        }
        return None;
    }
    None
}

/// Ищет `rclone`: рядом с exe, в каталоге программы, в PATH/стандартных местах.
pub fn rclone_path() -> String {
    if let Ok(value) = std::env::var("RCLONE") {
        if !value.is_empty() {
            return value;
        }
    }
    let name = if cfg!(windows) {
        "rclone.exe"
    } else {
        "rclone"
    };
    let mut candidates = Vec::new();
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            candidates.push(dir.join(name));
            // macOS-мастер запускается из payload/bin, а вложенный rclone
            // лежит в payload/rclone — на уровень выше. Для установленных
            // бинарей сначала сработает кандидат из bin.
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join(name));
            }
        }
    }
    candidates.push(paths::bin_dir().join(name));
    candidates.push(paths::home().join(".local/bin").join(name));
    candidates.push(paths::install_dir().join(name));
    for candidate in candidates {
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    name.to_string()
}

/// Завершает процесс по pid: на Unix сначала SIGTERM, затем через grace-период
/// SIGKILL, если процесс не завершился; на Windows — taskkill /F.
pub fn terminate(pid: u32) {
    #[cfg(windows)]
    {
        let mut command = Command::new("taskkill");
        command.args(["/PID", &pid.to_string(), "/T", "/F"]);
        windows::no_window(&mut command);
        let _ = command.output();
    }
    #[cfg(not(windows))]
    {
        let pid_text = pid.to_string();
        let _ = Command::new("kill").args(["-TERM", &pid_text]).status();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !process_running(pid) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = Command::new("kill").args(["-KILL", &pid_text]).status();
    }
}

/// Есть ли живой процесс с таким pid. Зомби считаем завершившимся: его
/// родитель ещё не сделал wait, но файлы и каналы уже закрыты.
#[cfg(not(windows))]
fn process_running(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            let state = String::from_utf8_lossy(&output.stdout);
            let state = state.trim();
            !state.is_empty() && !state.starts_with('Z')
        })
        .unwrap_or(false)
}

/// Запускает процесс отдельно от текущего (без окна на Windows).
pub fn spawn_detached(path: &Path, args: &[&str]) -> bool {
    let mut command = Command::new(path);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    windows::no_window(&mut command);
    command.spawn().is_ok()
}

/// Путь к соседнему исполняемому файлу программы (control, menu, tray, ...).
pub fn app_path(name: &str) -> PathBuf {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.join(&file)))
        .unwrap_or_else(|| PathBuf::from(file))
}

/// Открывает URL в браузере по умолчанию.
#[allow(unreachable_code)]
pub fn open_url(url: &str) -> bool {
    #[cfg(windows)]
    {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", ""]).arg(url);
        windows::no_window(&mut command);
        return command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// Диалог выбора существующей папки. `None` при отмене/недоступности.
#[allow(unreachable_code)]
pub fn pick_folder(title: &str, start: &str) -> Option<String> {
    #[cfg(windows)]
    {
        return windows::pick_folder(title, start);
    }
    #[cfg(not(windows))]
    if cfg!(target_os = "macos") {
        let script = if start.trim().is_empty() {
            format!("POSIX path of (choose folder with prompt \"{title}\")")
        } else {
            format!(
                "POSIX path of (choose folder with prompt \"{title}\" default location POSIX file {})",
                serde_json::to_string(start).ok()?
            )
        };
        let output = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }
    for (program, args) in [
        ("kdialog", vec!["--getexistingdirectory", start]),
        ("zenity", vec!["--file-selection", "--directory"]),
    ] {
        let Ok(output) = Command::new(program).args(args).output() else {
            continue;
        };
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(path);
            }
        }
    }
    None
}

/// Диалог выбора файла. `None` при отмене/недоступности.
#[allow(unreachable_code)]
pub fn pick_file(title: &str, start: &str) -> Option<String> {
    #[cfg(windows)]
    {
        return windows::pick_file(title, start);
    }
    #[cfg(not(windows))]
    if cfg!(target_os = "macos") {
        let script = if start.trim().is_empty() {
            format!("POSIX path of (choose file with prompt \"{title}\")")
        } else {
            format!(
                "POSIX path of (choose file with prompt \"{title}\" default location POSIX file {})",
                serde_json::to_string(start).ok()?
            )
        };
        let output = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }
    for (program, args) in [
        ("kdialog", vec!["--getopenfilename", start]),
        ("zenity", vec!["--file-selection"]),
    ] {
        let Ok(output) = Command::new(program).args(args).output() else {
            continue;
        };
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(path);
            }
        }
    }
    None
}

/// Текстовый ввод (на Windows — WinForms; на других ОС нет).
pub fn ask_text(title: &str, label: &str, password: bool) -> Option<String> {
    #[cfg(windows)]
    {
        return windows::ask_text(title, label, password);
    }
    #[cfg(not(windows))]
    {
        let _ = (title, label, password);
        None
    }
}

/// Вопрос «да/нет». На Windows — MessageBox, на других ОС — false.
pub fn confirm(title: &str, text: &str) -> bool {
    #[cfg(windows)]
    {
        return windows::confirm(title, text);
    }
    #[cfg(not(windows))]
    {
        let _ = (title, text);
        false
    }
}

/// Информационное сообщение (Windows — MessageBox).
pub fn message(title: &str, text: &str) {
    #[cfg(windows)]
    {
        windows::message(title, text);
    }
    #[cfg(not(windows))]
    {
        eprintln!("{title}: {text}");
    }
}

/// Ставит/убирает пункт «Яндекс.Диск» в контекстном меню.
/// `menu_exe` — путь к yandex-rclone-menu(.exe); на Linux/macOS не используется.
pub fn context_menu(menu_exe: &Path, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        return windows::set_context_menu(menu_exe, enabled);
    }
    #[cfg(not(windows))]
    {
        let _ = (menu_exe, enabled);
        Ok(())
    }
}

/// Включён ли пункт контекстного меню (Windows).
pub fn context_menu_status() -> bool {
    #[cfg(windows)]
    {
        return windows::context_menu_status();
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Включает/выключает автозапуск указанного exe (Windows: реестр `Run`).
pub fn autostart(exe: &Path, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        return windows::set_autostart(exe, enabled);
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, enabled);
        Ok(())
    }
}

/// Автозапуск индикатора в трее (Windows: отдельное значение в реестре `Run`).
/// Отдельное имя нужно, чтобы не перезаписывать автозапуск демона синхронизации.
pub fn tray_autostart(exe: &Path, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        return windows::set_tray_autostart(exe, enabled);
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, enabled);
        Ok(())
    }
}

pub fn tray_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        return windows::tray_autostart_enabled();
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Ставит/убирает Finder Quick Action (macOS). На других ОС — no-op.
pub fn finder_quick_action(enabled: bool, menu_exe: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return macos::finder_quick_action(enabled, menu_exe);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (enabled, menu_exe);
        Ok(())
    }
}

/// Включён ли Finder Quick Action (macOS).
pub fn finder_quick_action_status() -> bool {
    #[cfg(target_os = "macos")]
    {
        return macos::finder_quick_action_status();
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn xml_escape(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn uid(seed: u128) -> String {
        format!(
            "{:08X}-{:04X}-4{:03X}-8{:03X}-{:012X}",
            (seed & 0xffff_ffff) as u32,
            ((seed >> 32) & 0xffff) as u16,
            ((seed >> 48) & 0xfff) as u16,
            ((seed >> 60) & 0xfff) as u16,
            ((seed >> 72) & 0xffff_ffff_ffff) as u64
        )
    }

    fn workflow_document(command: &str) -> String {
        let base = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(1);
        let command = xml_escape(command);
        let (u1, u2, u3) = (uid(base), uid(base ^ 0x9e37), uid(base ^ 0x51ed));
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AMApplicationBuild</key><string>521</string>
  <key>AMApplicationVersion</key><string>2.10</string>
  <key>AMDocumentVersion</key><string>2</string>
  <key>actions</key>
  <array>
    <dict>
      <key>action</key>
      <dict>
        <key>AMAccepts</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Optional</key><true/>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>AMActionVersion</key><string>2.0.3</string>
        <key>AMApplication</key><array><string>Automator</string></array>
        <key>AMParameterProperties</key>
        <dict>
          <key>COMMAND_STRING</key><dict/>
          <key>CheckedForUserDefaultShell</key><dict/>
          <key>inputMethod</key><dict/>
          <key>shell</key><dict/>
          <key>source</key><dict/>
        </dict>
        <key>AMProvides</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>ActionBundlePath</key><string>/System/Library/Automator/Run Shell Script.action</string>
        <key>ActionName</key><string>Run Shell Script</string>
        <key>ActionParameters</key>
        <dict>
          <key>COMMAND_STRING</key><string>{command}</string>
          <key>CheckedForUserDefaultShell</key><true/>
          <key>inputMethod</key><integer>1</integer>
          <key>shell</key><string>/bin/sh</string>
          <key>source</key><string></string>
        </dict>
        <key>BundleIdentifier</key><string>com.apple.RunShellScript</string>
        <key>CFBundleVersion</key><string>2.0.3</string>
        <key>CanShowSelectedItemsWhenRun</key><false/>
        <key>CanShowWhenRun</key><true/>
        <key>Category</key><array><string>AMCategoryUtilities</string></array>
        <key>Class Name</key><string>RunShellScriptAction</string>
        <key>InputUUID</key><string>{u1}</string>
        <key>OutputUUID</key><string>{u2}</string>
        <key>UUID</key><string>{u3}</string>
        <key>UnlocalizedApplications</key><array><string>Automator</string></array>
        <key>arguments</key><dict/>
        <key>isViewVisible</key><integer>1</integer>
        <key>location</key><string>309.000000:253.000000</string>
        <key>nibPath</key><string>/System/Library/Automator/Run Shell Script.action/Contents/Resources/Base.lproj/main.nib</string>
      </dict>
      <key>isViewVisible</key><integer>1</integer>
    </dict>
  </array>
  <key>connectors</key><dict/>
  <key>workflowMetaData</key>
  <dict>
    <key>applicationBundleIDsByPath</key><dict/>
    <key>applicationPaths</key><array/>
    <key>inputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject</string>
    <key>outputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>presentationMode</key><integer>15</integer>
    <key>processesInput</key><integer>0</integer>
    <key>serviceApplicationBundleID</key><string>com.apple.finder</string>
    <key>serviceApplicationPath</key><string>/System/Library/CoreServices/Finder.app</string>
    <key>serviceInputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject</string>
    <key>serviceOutputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>serviceProcessesInput</key><integer>0</integer>
    <key>systemImageName</key><string>NSActionTemplate</string>
    <key>useAutomaticInputType</key><integer>0</integer>
    <key>workflowTypeIdentifier</key><string>com.apple.Automator.servicesMenu</string>
  </dict>
</dict>
</plist>
"#
        )
    }

    fn workflow_info() -> &'static str {
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.yandex.rclone.link</string>
  <key>CFBundleName</key><string>Яндекс.Диск — ссылка</string>
  <key>CFBundleVersion</key><string>1.0</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
</dict>
</plist>
"#
    }

    fn workflow_path() -> PathBuf {
        paths::home()
            .join("Library")
            .join("Services")
            .join("Яндекс.Диск — ссылка.workflow")
    }

    fn update_services() {
        let pbs = Path::new("/System/Library/CoreServices/pbs");
        if pbs.exists() {
            let _ = Command::new(pbs).arg("-update").output();
        }
    }

    pub fn finder_quick_action_status() -> bool {
        workflow_path().is_dir()
    }

    pub fn finder_quick_action(enabled: bool, menu_exe: &Path) -> Result<(), String> {
        let workflow = workflow_path();
        if !enabled {
            if workflow.exists() {
                fs::remove_dir_all(&workflow).map_err(|err| err.to_string())?;
            }
            update_services();
            return Ok(());
        }
        if !menu_exe.exists() {
            return Err(format!("не найден {}", menu_exe.display()));
        }
        let contents = workflow.join("Contents");
        if contents.exists() {
            fs::remove_dir_all(&contents).map_err(|err| err.to_string())?;
        }
        fs::create_dir_all(&contents).map_err(|err| err.to_string())?;
        let command = format!("exec \"{}\" --copy \"$@\"", menu_exe.display());
        fs::write(contents.join("Info.plist"), workflow_info()).map_err(|err| err.to_string())?;
        fs::write(contents.join("document.wflow"), workflow_document(&command))
            .map_err(|err| err.to_string())?;

        let store = paths::share_dir()
            .join("integrations")
            .join(workflow.file_name().unwrap_or_default());
        let _ = fs::remove_dir_all(&store);
        if let Some(parent) = store.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = copy_dir_all(&workflow, &store);
        update_services();
        Ok(())
    }

    fn copy_dir_all(source: &Path, target: &Path) -> std::io::Result<()> {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let destination = target.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_dir_all(&entry.path(), &destination)?;
            } else {
                fs::copy(entry.path(), &destination)?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_NAME: &str = "Яндекс.Диск";
    const RUN_TRAY_NAME: &str = "Яндекс.Диск (индикатор)";
    const MENU_ROOTS: [&str; 2] = [
        r"Software\Classes\*\shell\Яндекс.Диск",
        r"Software\Classes\Directory\shell\Яндекс.Диск",
    ];

    pub fn no_window(command: &mut Command) {
        command.creation_flags(CREATE_NO_WINDOW);
    }

    /// Запускает PowerShell-скрипт диалога, не показывая консольное окно.
    fn run_powershell(script: &str) -> Option<Output> {
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-Sta",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ]);
        no_window(&mut command);
        command.output().ok()
    }

    fn exe(name: &str) -> PathBuf {
        let file = format!("{name}.exe");
        if let Ok(current) = std::env::current_exe() {
            if let Some(dir) = current.parent() {
                let candidate = dir.join(&file);
                if candidate.exists() {
                    return candidate;
                }
            }
        }
        let candidate = paths::bin_dir().join(&file);
        if candidate.exists() {
            return candidate;
        }
        PathBuf::from(file)
    }

    fn sync_exe() -> PathBuf {
        exe("yandex-rclone-sync")
    }

    fn pid_path() -> PathBuf {
        paths::state_dir().join("yandex-rclone-sync.pid")
    }

    fn read_pid() -> u32 {
        if let Some(pid) = fs::read_to_string(pid_path())
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        {
            // PID-файл мог остаться после аварийного завершения или перезагрузки:
            // не отдаём мёртвый PID, а смотрим актуальный status.json.
            if process_alive(pid) {
                return pid;
            }
        }
        // Демон, запущенный из автозапуска, pid-файл не пишет — берём из status.json,
        // но только если процесс с этим PID действительно жив: иначе stop/restart
        // может завершить чужой процесс, которому достался старый PID.
        fs::read_to_string(paths::status_path())
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get("pid").and_then(serde_json::Value::as_u64))
            .map(|pid| pid as u32)
            .filter(|pid| process_alive(*pid))
            .unwrap_or(0)
    }

    fn process_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let mut command = Command::new("tasklist");
        command.args(["/FI", &format!("PID eq {pid}"), "/NH"]);
        no_window(&mut command);
        command
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }

    fn start_sync() -> Result<u32, String> {
        let target = sync_exe();
        if !target.exists() {
            return Err(format!("не найден {}", target.display()));
        }
        let mut command = Command::new(&target);
        command
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn().map_err(|err| err.to_string())?;
        let pid = child.id();
        let _ = fs::create_dir_all(paths::state_dir());
        let _ = fs::write(pid_path(), pid.to_string());
        Ok(pid)
    }

    fn stop_sync() -> Result<(), String> {
        let pid = read_pid();
        if pid > 0 {
            let mut command = Command::new("taskkill");
            command.args(["/PID", &pid.to_string(), "/T", "/F"]);
            no_window(&mut command);
            let _ = command.output();
        }
        let _ = fs::remove_file(pid_path());
        Ok(())
    }

    fn run_value_named(name: &str) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_READ)
            .ok()?
            .get_value::<String, _>(name)
            .ok()
    }

    fn run_value() -> Option<String> {
        run_value_named(RUN_NAME)
    }

    fn set_run_named(name: &str, value: &str) -> Result<(), String> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(RUN_KEY)
            .map_err(|err| err.to_string())?
            .0;
        key.set_value(name, &value.to_string())
            .map_err(|err| err.to_string())
    }

    fn set_run_value(value: &str) -> Result<(), String> {
        set_run_named(RUN_NAME, value)
    }

    fn remove_run_named(name: &str) {
        if let Ok(key) =
            RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
        {
            let _ = key.delete_value(name);
        }
    }

    fn remove_run_value() {
        remove_run_named(RUN_NAME);
    }

    pub fn service(args: &[&str]) -> Option<ServiceResult> {
        let action = args.first().copied().unwrap_or("");
        let result = match action {
            "is-active" => {
                let active = process_alive(read_pid());
                ServiceResult::ok(if active { "active\n" } else { "inactive\n" })
            }
            "is-enabled" => ServiceResult::ok(if run_value().is_some() {
                "enabled\n"
            } else {
                "disabled\n"
            }),
            "start" => match start_sync() {
                Ok(_) => ServiceResult::ok(""),
                Err(err) => ServiceResult::err(err),
            },
            "restart" => {
                let _ = stop_sync();
                match start_sync() {
                    Ok(_) => ServiceResult::ok(""),
                    Err(err) => ServiceResult::err(err),
                }
            }
            "stop" => match stop_sync() {
                Ok(()) => ServiceResult::ok(""),
                Err(err) => ServiceResult::err(err),
            },
            "enable" => {
                let cmd = format!("\"{}\"", sync_exe().display());
                match set_run_value(&cmd) {
                    Ok(()) => ServiceResult::ok(""),
                    Err(err) => ServiceResult::err(err),
                }
            }
            "disable" => {
                remove_run_value();
                ServiceResult::ok("")
            }
            other => ServiceResult::err(format!("неизвестное действие: {other}")),
        };
        Some(result)
    }

    pub fn set_autostart(exe: &Path, enabled: bool) -> Result<(), String> {
        if enabled {
            let cmd = format!("\"{}\"", exe.display());
            set_run_value(&cmd)
        } else {
            remove_run_value();
            Ok(())
        }
    }

    pub fn set_tray_autostart(exe: &Path, enabled: bool) -> Result<(), String> {
        if enabled {
            let cmd = format!("\"{}\"", exe.display());
            set_run_named(RUN_TRAY_NAME, &cmd)
        } else {
            remove_run_named(RUN_TRAY_NAME);
            Ok(())
        }
    }

    pub fn tray_autostart_enabled() -> bool {
        run_value_named(RUN_TRAY_NAME).is_some()
    }

    pub fn set_context_menu(menu_exe: &Path, enabled: bool) -> Result<(), String> {
        let cmd = format!("\"{}\" --copy \"%1\"", menu_exe.display());
        for root in MENU_ROOTS {
            let key_path = format!(r"{root}\command");
            if enabled {
                let key = RegKey::predef(HKEY_CURRENT_USER)
                    .create_subkey(&key_path)
                    .map_err(|err| err.to_string())?
                    .0;
                key.set_value("", &cmd).map_err(|err| err.to_string())?;
            } else {
                let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(root);
            }
        }
        Ok(())
    }

    pub fn context_menu_status() -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(&format!(r"{}\command", MENU_ROOTS[0]), KEY_READ)
            .is_ok()
    }

    fn ps_quote(text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }

    pub fn pick_file(title: &str, start: &str) -> Option<String> {
        let script = format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
             Add-Type -AssemblyName System.Windows.Forms; \
             $d = New-Object System.Windows.Forms.OpenFileDialog; \
             $d.Title = {}; \
             if ({} -ne '') {{ $d.InitialDirectory = {} }}; \
             if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $d.FileName }}",
            ps_quote(title),
            ps_quote(start),
            ps_quote(start)
        );
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Sta",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if path.is_empty() {
            None
        } else {
            Some(path)
        }
    }

    pub fn ask_text(title: &str, label: &str, password: bool) -> Option<String> {
        let mask = if password { "$true" } else { "$false" };
        let script = format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
             Add-Type -AssemblyName System.Windows.Forms; \
             Add-Type -AssemblyName System.Drawing; \
             $f = New-Object System.Windows.Forms.Form; \
             $f.Text = {}; $f.Size = New-Object System.Drawing.Size(460, 180); \
             $f.StartPosition = 'CenterScreen'; \
             $l = New-Object System.Windows.Forms.Label; $l.Text = {}; \
             $l.Location = New-Object System.Drawing.Point(12, 12); \
             $l.Size = New-Object System.Drawing.Size(430, 50); \
             $t = New-Object System.Windows.Forms.TextBox; \
             $t.Location = New-Object System.Drawing.Point(12, 70); \
             $t.Size = New-Object System.Drawing.Size(430, 20); \
             $t.UseSystemPasswordChar = {mask}; \
             $b = New-Object System.Windows.Forms.Button; $b.Text = 'OK'; \
             $b.DialogResult = 'OK'; \
             $b.Location = New-Object System.Drawing.Point(12, 110); \
             $c = New-Object System.Windows.Forms.Button; $c.Text = 'Отмена'; \
             $c.DialogResult = 'Cancel'; \
             $c.Location = New-Object System.Drawing.Point(100, 110); \
             $f.Controls.Add($l); $f.Controls.Add($t); \
             $f.Controls.Add($b); $f.Controls.Add($c); \
             $f.AcceptButton = $b; $f.CancelButton = $c; \
             if ($f.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $t.Text }}",
            ps_quote(title),
            ps_quote(label)
        );
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Sta",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    pub fn confirm(title: &str, text: &str) -> bool {
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $r = [System.Windows.Forms.MessageBox]::Show({}, {}, \
             [System.Windows.Forms.MessageBoxButtons]::YesNo, \
             [System.Windows.Forms.MessageBoxIcon]::Question); \
             if ($r -eq [System.Windows.Forms.DialogResult]::Yes) {{ 'yes' }}",
            ps_quote(text),
            ps_quote(title)
        );
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-Sta",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim() == "yes")
            .unwrap_or(false)
    }

    pub fn message(title: &str, text: &str) {
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             [System.Windows.Forms.MessageBox]::Show({}, {}, \
             [System.Windows.Forms.MessageBoxButtons]::OK, \
             [System.Windows.Forms.MessageBoxIcon]::Information) | Out-Null",
            ps_quote(text),
            ps_quote(title)
        );
        let _ = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Sta",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output();
    }

    pub fn pick_folder(title: &str, start: &str) -> Option<String> {
        let script = format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
             Add-Type -AssemblyName System.Windows.Forms; \
             $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $d.Description = {}; \
             if ({} -ne '') {{ $d.SelectedPath = {} }}; \
             if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $d.SelectedPath }}",
            ps_quote(title),
            ps_quote(start),
            ps_quote(start)
        );
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Sta",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if path.is_empty() {
            None
        } else {
            Some(path)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn terminate_escalates_and_stops_process() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        terminate(pid);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("процесс не завершился после terminate");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!process_running(pid));
    }

    #[test]
    fn missing_pid_is_not_running() {
        assert!(!process_running(0));
        assert!(!process_running(4_000_000));
    }
}
