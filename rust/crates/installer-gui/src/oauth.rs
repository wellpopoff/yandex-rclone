//! Интерактивная авторизация Яндекса через `rclone authorize`.

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

use yandex_rclone_core::paths;
use yandex_rclone_setup as setup;

pub enum OAuthEvent {
    Url(String),
    Log(String),
    Done(Result<(), String>),
}

pub struct OAuthJob {
    pub rx: Receiver<OAuthEvent>,
    cancel: Arc<AtomicBool>,
    pid: Arc<Mutex<Option<u32>>>,
}

impl OAuthJob {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(pid) = *self.pid.lock().unwrap() {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/F"])
                    .creation_flags(0x0800_0000)
                    .status();
            }
            #[cfg(not(windows))]
            {
                let _ = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .status();
            }
        }
    }
}

impl Drop for OAuthJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn start_authorize() -> OAuthJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let pid = Arc::new(Mutex::new(None));
    let thread_cancel = cancel.clone();
    let thread_pid = pid.clone();

    thread::spawn(move || {
        let mut command = Command::new(setup::rclone_path());
        command.args(["authorize", "yandex", "--auth-no-open-browser"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = match command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                let _ = tx.send(OAuthEvent::Done(Err(format!(
                    "не удалось запустить rclone authorize: {err}"
                ))));
                return;
            }
        };

        *thread_pid.lock().unwrap() = Some(child.id());
        let stderr = child.stderr.take();
        let stdout = child.stdout.take();

        let err_tx = tx.clone();
        let err_thread = stderr.map(|stderr| {
            thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    if let Some(url) = extract_url(&line) {
                        let _ = err_tx.send(OAuthEvent::Url(url));
                    } else {
                        let _ = err_tx.send(OAuthEvent::Log(clean_notice(&line)));
                    }
                }
            })
        });

        let out_buf = Arc::new(Mutex::new(String::new()));
        let out_thread = stdout.map(|mut stdout| {
            let buf = out_buf.clone();
            thread::spawn(move || {
                let mut text = String::new();
                let _ = stdout.read_to_string(&mut text);
                *buf.lock().unwrap() = text;
            })
        });

        let status = child.wait();
        if let Some(handle) = err_thread {
            let _ = handle.join();
        }
        if let Some(handle) = out_thread {
            let _ = handle.join();
        }
        *thread_pid.lock().unwrap() = None;

        if thread_cancel.load(Ordering::Relaxed) {
            let _ = tx.send(OAuthEvent::Done(Err("авторизация отменена".into())));
            return;
        }

        let result = match status {
            Ok(status) if status.success() => {
                let output = out_buf.lock().unwrap().clone();
                match extract_token(&output) {
                    Some(token) => finalize_token(&token),
                    None => Err("rclone не вернул токен доступа".into()),
                }
            }
            Ok(status) => Err(format!(
                "rclone authorize завершился с кодом {:?}",
                status.code()
            )),
            Err(err) => Err(format!("rclone authorize: {err}")),
        };
        let _ = tx.send(OAuthEvent::Done(result));
    });

    OAuthJob { rx, cancel, pid }
}

/// Записывает в rclone.conf готовый токен (JSON), полученный на другой машине.
pub fn apply_token(token: String) -> OAuthJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let pid = Arc::new(Mutex::new(None));
    thread::spawn(move || {
        let token = extract_token(&token).unwrap_or(token);
        let result = finalize_token(&token);
        let _ = tx.send(OAuthEvent::Done(result));
    });
    OAuthJob { rx, cancel, pid }
}

fn finalize_token(token: &str) -> Result<(), String> {
    let conf = paths::rclone_config();
    let had_conf = conf.exists();
    let backup = setup::backup_conf(&conf, "before-oauth")
        .map_err(|err| format!("не удалось сделать резервную копию rclone.conf: {err:#}"))?;
    let output = setup::run_rclone(
        &[
            "config".to_string(),
            "create".to_string(),
            "yandex".to_string(),
            "yandex".to_string(),
            format!("token={token}"),
            "--non-interactive".to_string(),
        ],
        60,
    )
    .map_err(|err| format!("rclone config create: {err:#}"))?;
    if !output.status.success() {
        restore(&conf, &backup, had_conf);
        return Err(format!(
            "не удалось записать remote «yandex»: {}",
            setup::last_error(&output)
        ));
    }
    setup::chmod600(&conf);

    match setup::verify("yandex") {
        Ok(result) if result.ok => Ok(()),
        Ok(result) => {
            restore(&conf, &backup, had_conf);
            Err(format!("проверка доступа не прошла: {}", result.error))
        }
        Err(err) => {
            restore(&conf, &backup, had_conf);
            Err(format!("проверка доступа: {err:#}"))
        }
    }
}

fn restore(conf: &std::path::Path, backup: &std::path::Path, had_conf: bool) {
    if had_conf {
        setup::restore_conf(conf, backup);
    } else {
        let _ = std::fs::remove_file(conf);
    }
}

fn extract_url(line: &str) -> Option<String> {
    if let Some(index) = line.find("following link:") {
        let url = line[index + "following link:".len()..].trim();
        if url.starts_with("http") {
            return Some(url.to_string());
        }
    }
    let start = line.find("http://").or_else(|| line.find("https://"))?;
    let rest = &line[start..];
    let end = rest
        .find(|ch: char| ch.is_whitespace())
        .unwrap_or(rest.len());
    Some(rest[..end].trim_end_matches([',', '.']).to_string())
}

fn extract_token(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| line.starts_with('{') && line.contains("access_token"))
        .map(ToString::to_string)
}

fn clean_notice(line: &str) -> String {
    let mut text = line;
    // Убираем вид "2026/12/07 14:02:28 NOTICE: ".
    if let Some(index) = text.find("NOTICE:") {
        text = text[index + "NOTICE:".len()..].trim();
    } else if let Some(index) = text.find("ERROR:") {
        text = text[index + "ERROR:".len()..].trim();
    }
    text.to_string()
}
