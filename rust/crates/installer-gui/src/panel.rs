//! Окно-панель «Яндекс.Диск» для Windows (замена плазмоида).
//!
//! Открывается из трея: `YandexDiskConfigurator.exe --panel [--tab <имя>]`.
//! Показывает статус синхронизации, дерево папок облака, конфликты,
//! пропущенные файлы, обновления и все настройки (через `control`).

use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{json, Value};

use yandex_rclone_core::{paths, platform};

use crate::settings::SettingsForm;
use crate::theme::{self, ButtonKind, ThemeMode};
use crate::tree::{self, build_tree, Node};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelTab {
    Status,
    Folders,
    Conflicts,
    Skipped,
    Updates,
    Settings,
}

struct StatusUpdate {
    status: Value,
    update: Value,
}

type JobResult = Result<Value, String>;
type JobDone = Box<dyn FnOnce(&mut PanelApp, JobResult)>;

fn control_path() -> PathBuf {
    if let Ok(value) = std::env::var("YANDEX_RCLONE_CONTROL") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    let local = platform::app_path("yandex-rclone-control");
    if local.exists() {
        return local;
    }
    let installed = paths::install_dir().join(if cfg!(windows) {
        "yandex-rclone-control.exe"
    } else {
        "yandex-rclone-control"
    });
    if installed.exists() {
        return installed;
    }
    local
}

enum ControlEvent {
    Line(bool, String),
    Eof(bool),
}

/// Запускает `yandex-rclone-control` и разбирает JSON из stdout.
///
/// На Windows дочерние процессы (sync/трей), запущенные из control, могут
/// унаследовать stdout/stderr pipe и не дать ему закрыться после выхода
/// control. Поэтому ждём EOF не дольше 700 мс после завершения процесса,
/// а собранные строки разбираем в любом случае.
fn control(args: &[&str]) -> JobResult {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    let mut command = Command::new(control_path());
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("не удалось запустить control: {err}"))?;
    let (tx, rx) = channel::<ControlEvent>();
    let mut threads = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        threads.push(std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx.send(ControlEvent::Line(true, line));
            }
            let _ = tx.send(ControlEvent::Eof(true));
        }));
    } else {
        let _ = tx.send(ControlEvent::Eof(true));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        threads.push(std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx.send(ControlEvent::Line(false, line));
            }
            let _ = tx.send(ControlEvent::Eof(false));
        }));
    } else {
        let _ = tx.send(ControlEvent::Eof(false));
    }
    drop(tx);

    let status = child
        .wait()
        .map_err(|err| format!("не удалось дождаться control: {err}"))?;
    let deadline = Instant::now() + Duration::from_millis(700);
    let mut stdout_lines: Vec<String> = Vec::new();
    let mut stderr_lines: Vec<String> = Vec::new();
    let mut out_eof = false;
    let mut err_eof = false;
    while !(out_eof && err_eof) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(ControlEvent::Line(true, line)) => stdout_lines.push(line),
            Ok(ControlEvent::Line(false, line)) => stderr_lines.push(line),
            Ok(ControlEvent::Eof(true)) => out_eof = true,
            Ok(ControlEvent::Eof(false)) => err_eof = true,
            Err(_) => break,
        }
    }
    // Не join-им читающие потоки: если pipe унаследован долгоживущим
    // потомком, они завершатся вместе с процессом панели.
    drop(threads);

    let stdout = stdout_lines.join("\n");
    let stderr = stderr_lines.join("\n").trim().to_string();
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .unwrap_or("");
    if line.is_empty() {
        let detail = if stderr.is_empty() {
            format!("код выхода {}", status.code().unwrap_or(-1))
        } else {
            stderr
        };
        return Err(format!(
            "control {} не вернул JSON: {detail}",
            args.join(" ")
        ));
    }
    let value: Value =
        serde_json::from_str(line).map_err(|err| format!("некорректный ответ control: {err}"))?;
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        let error = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("неизвестная ошибка")
            .to_string();
        return Err(error);
    }
    Ok(value)
}

fn str_value(value: &Value, key: &str) -> String {
    value
        .get(key)
        .map(|item| {
            if let Some(text) = item.as_str() {
                text.to_string()
            } else if item.is_null() {
                String::new()
            } else {
                item.to_string()
            }
        })
        .unwrap_or_default()
}

fn u64_value(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn read_json_file(path: &std::path::Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.is_object().then_some(value)
}

fn status_detail_text(state: &str, status: &Value) -> String {
    match state {
        "syncing" => {
            let folder = str_value(status, "folder");
            let done = u64_value(status, "foldersDone");
            let total = u64_value(status, "foldersTotal");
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
        "error" => {
            let error = str_value(status, "lastError");
            if error.is_empty() {
                "ошибка".to_string()
            } else {
                error
            }
        }
        "paused" => "синхронизация приостановлена".to_string(),
        "stopped" => "служба остановлена".to_string(),
        "offline" => "нет связи с облаком".to_string(),
        _ => "ожидание изменений".to_string(),
    }
}

fn sync_service_active() -> bool {
    let mut lock = platform::FileLock::new();
    matches!(lock.acquire(&paths::lock_path()), Ok(false))
}

fn read_status_snapshot() -> Option<Value> {
    let mut status = read_json_file(&paths::status_path())?;
    let cfg = yandex_rclone_core::config::Config::load(&paths::config_path());
    let active = sync_service_active();
    let raw_state = status
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let state = if active {
        raw_state
    } else {
        "stopped".to_string()
    };
    let detail = status_detail_text(&state, &status);
    if let Some(map) = status.as_object_mut() {
        map.insert("state".to_string(), json!(state));
        map.insert("active".to_string(), json!(active));
        map.insert("detail".to_string(), json!(detail));
        map.insert("folders".to_string(), json!(cfg.folders));
        map.insert("localRoot".to_string(), json!(cfg.local_root));
        map.insert("intervalSeconds".to_string(), json!(cfg.interval_seconds));
        map.insert("conflictResolve".to_string(), json!(cfg.conflict_resolve));
        map.insert("conflictLoser".to_string(), json!(cfg.conflict_loser));
        map.insert("notify".to_string(), cfg.notify.clone());
    }
    Some(status)
}

fn fmt_bytes(value: f64) -> String {
    let mut number = value;
    for unit in ["Б", "КБ", "МБ", "ГБ", "ТБ"] {
        if number.abs() < 1024.0 || unit == "ТБ" {
            return if unit == "Б" {
                format!("{number:.0} {unit}")
            } else {
                format!("{number:.1} {unit}")
            };
        }
        number /= 1024.0;
    }
    String::new()
}

fn short_time(iso: &str) -> String {
    if iso.is_empty() {
        return String::new();
    }
    iso.replace('T', " ").chars().take(16).collect()
}

fn sanitize_folder_name(name: &str) -> String {
    name.replace('\\', "/").trim_matches('/').to_string()
}

struct PanelApp {
    tab: PanelTab,
    status: Value,
    update_state: Value,
    status_rx: Receiver<StatusUpdate>,

    job_rx: Option<Receiver<JobResult>>,
    job_done: Option<JobDone>,
    job_label: String,

    cloud_folders: Vec<String>,
    folder_tree: Node,
    selected: std::collections::BTreeSet<String>,
    expanded: std::collections::BTreeSet<String>,
    lazy_empty: std::collections::BTreeSet<String>,
    folder_filter: String,
    folders_loaded: bool,
    folders_initialized: bool,

    form: SettingsForm,
    form_loaded: bool,
    settings_initial_autostart: bool,
    settings_initial_link_menu: bool,
    settings_info: String,
    settings_baseline_form: Option<SettingsForm>,
    settings_baseline_patch: Option<Value>,

    theme_mode: ThemeMode,
    dark: bool,
    next_theme_check: Instant,

    pending_uncheck: Option<(String, String)>,
    confirm_delete_conflict: Option<(String, String)>,
    confirm_update: bool,

    message: String,
    error: Option<String>,
}

impl PanelApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::setup_fonts(&cc.egui_ctx);
        let theme_mode = theme::load_mode();
        let dark = theme::is_dark(theme_mode);
        theme::apply(&cc.egui_ctx, dark);
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut tab = PanelTab::Status;
        let mut index = 0;
        while index < args.len() {
            if args[index] == "--tab" && index + 1 < args.len() {
                tab = match args[index + 1].as_str() {
                    "folders" => PanelTab::Folders,
                    "conflicts" => PanelTab::Conflicts,
                    "skipped" => PanelTab::Skipped,
                    "updates" => PanelTab::Updates,
                    "settings" => PanelTab::Settings,
                    _ => PanelTab::Status,
                };
                index += 2;
            } else {
                index += 1;
            }
        }

        // Статус и обновления читаем напрямую из JSON-файлов, без запуска
        // `control` каждые 2 секунды: постоянные дочерние процессы и потоки
        // чтения pipe давали утечку памяти и лишнюю нагрузку.
        let (status_tx, status_rx) = channel();
        std::thread::spawn(move || {
            let mut last_status = Value::Null;
            let mut last_update = Value::Null;
            loop {
                if let Some(status) = read_status_snapshot() {
                    last_status = status;
                }
                if let Some(update) = read_json_file(&paths::update_state()) {
                    last_update = update;
                }
                if status_tx
                    .send(StatusUpdate {
                        status: last_status.clone(),
                        update: last_update.clone(),
                    })
                    .is_err()
                {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });

        let mut cloud_folders: Vec<String> = Vec::new();
        if let Ok(value) = control(&["cloud-folders"]) {
            if let Some(items) = value.get("folders").and_then(Value::as_array) {
                cloud_folders = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
            }
        }
        let folder_tree = build_tree(&cloud_folders);
        let folders_loaded = !cloud_folders.is_empty();

        Self {
            tab,
            status: Value::Null,
            update_state: Value::Null,
            status_rx,
            job_rx: None,
            job_done: None,
            job_label: String::new(),
            cloud_folders,
            folder_tree,
            selected: std::collections::BTreeSet::new(),
            expanded: std::collections::BTreeSet::new(),
            lazy_empty: std::collections::BTreeSet::new(),
            folder_filter: String::new(),
            folders_loaded,
            folders_initialized: false,
            form: SettingsForm::default(),
            form_loaded: false,
            settings_initial_autostart: false,
            settings_initial_link_menu: false,
            settings_info: String::new(),
            settings_baseline_form: None,
            settings_baseline_patch: None,
            theme_mode,
            dark,
            next_theme_check: Instant::now() + Duration::from_secs(2),
            pending_uncheck: None,
            confirm_delete_conflict: None,
            confirm_update: false,
            message: String::new(),
            error: None,
        }
    }

    fn busy(&self) -> bool {
        self.job_rx.is_some()
    }

    fn start_job<F, G>(&mut self, ctx: &egui::Context, label: &str, work: F, done: G)
    where
        F: FnOnce() -> JobResult + Send + 'static,
        G: FnOnce(&mut PanelApp, JobResult) + 'static,
    {
        if self.busy() {
            self.message = "Дождитесь завершения текущей операции…".into();
            return;
        }
        self.error = None;
        self.message.clear();
        let (tx, rx) = channel();
        self.job_rx = Some(rx);
        self.job_done = Some(Box::new(done));
        self.job_label = label.to_string();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = work();
            let _ = tx.send(result);
            repaint.request_repaint();
        });
    }

    fn spawn_action(
        &mut self,
        ctx: &egui::Context,
        label: &str,
        args: Vec<String>,
        ok_message: &'static str,
    ) {
        let args_for_work = args.clone();
        let job_label = label.to_string();
        self.start_job(
            ctx,
            &job_label,
            move || {
                let refs: Vec<&str> = args_for_work.iter().map(String::as_str).collect();
                control(&refs)
            },
            move |app, result| match result {
                Ok(value) => {
                    let note = value
                        .get("note")
                        .and_then(Value::as_str)
                        .unwrap_or(ok_message);
                    app.message = note.to_string();
                    app.error = None;
                }
                Err(err) => app.error = Some(err),
            },
        );
    }

    fn poll_jobs(&mut self) {
        let mut result = None;
        if let Some(rx) = &self.job_rx {
            if let Ok(value) = rx.try_recv() {
                result = Some(value);
                self.job_rx = None;
            }
        }
        if let Some(value) = result {
            self.job_label.clear();
            if let Some(done) = self.job_done.take() {
                done(self, value);
            }
        }
    }

    fn refresh_folders(&mut self, ctx: &egui::Context) {
        self.start_job(
            ctx,
            "Обновление корневого списка папок…",
            || control(&["list-subfolders", ""]),
            |app, result| match result {
                Ok(value) => {
                    if let Some(items) = value.get("folders").and_then(Value::as_array) {
                        for item in items.iter().filter_map(Value::as_str) {
                            let name = sanitize_folder_name(item);
                            if !name.is_empty()
                                && !app.cloud_folders.iter().any(|known| known == &name)
                            {
                                app.cloud_folders.push(name);
                            }
                        }
                        app.cloud_folders.sort();
                        app.cloud_folders.dedup();
                        app.folder_tree = build_tree(&app.cloud_folders);
                        app.folders_loaded = true;
                        app.message = format!(
                            "Корневой список папок обновлён: {}.",
                            app.cloud_folders.len()
                        );
                    }
                }
                Err(err) => app.error = Some(format!("Не удалось обновить папки: {err}")),
            },
        );
    }

    fn load_subfolders(&mut self, ctx: &egui::Context, path: String) {
        let path_for_work = path.clone();
        self.start_job(
            ctx,
            "Загрузка подпапок…",
            move || control(&["list-subfolders", &path_for_work]),
            move |app, result| match result {
                Ok(value) => {
                    let items = value
                        .get("folders")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if items.is_empty() {
                        app.lazy_empty.insert(path.clone());
                    } else {
                        for item in items {
                            if let Some(name) = item.as_str() {
                                let child = format!("{path}/{}", sanitize_folder_name(name));
                                if !app.cloud_folders.iter().any(|known| known == &child) {
                                    app.cloud_folders.push(child);
                                }
                            }
                        }
                        app.folder_tree = build_tree(&app.cloud_folders);
                    }
                }
                Err(err) => app.error = Some(format!("Не удалось загрузить подпапки: {err}")),
            },
        );
    }

    fn set_folder_checked(&mut self, ctx: &egui::Context, path: &str, checked: bool) {
        if checked {
            tree::toggle(&mut self.selected, path, true);
            let folder = path.to_string();
            let folder_for_work = folder.clone();
            self.start_job(
                ctx,
                "Включение папки…",
                move || control(&["set-folder", &folder_for_work, "on"]),
                move |app, result| match result {
                    Ok(_) => app.message = format!("Папка «{folder}» включена."),
                    Err(err) => {
                        app.error = Some(err);
                        tree::toggle(&mut app.selected, &folder, false);
                    }
                },
            );
            return;
        }
        // Снятие галочки: если локальная копия есть и не пуста — спрашиваем.
        match control(&["folder-local-state", path]) {
            Ok(state) => {
                let exists = state
                    .get("exists")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let has_content = state
                    .get("hasContent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if exists && has_content {
                    let local = state
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or(path)
                        .to_string();
                    self.pending_uncheck = Some((path.to_string(), local));
                    return;
                }
            }
            Err(_) => {}
        }
        self.apply_uncheck(ctx, path, "off");
    }

    fn apply_uncheck(&mut self, ctx: &egui::Context, path: &str, mode: &str) {
        tree::toggle(&mut self.selected, path, false);
        let folder = path.to_string();
        let mode = mode.to_string();
        let mode_for_work = mode.clone();
        let folder_for_work = folder.clone();
        self.start_job(
            ctx,
            "Отключение папки…",
            move || control(&["set-folder", &folder_for_work, &mode_for_work]),
            move |app, result| match result {
                Ok(_) => {
                    app.message = if mode == "off-delete" {
                        format!("Папка «{folder}» удалена локально и отключена.")
                    } else {
                        format!("Папка «{folder}» отключена от синхронизации.")
                    };
                }
                Err(err) => app.error = Some(err),
            },
        );
    }

    fn load_settings(&mut self, ctx: &egui::Context) {
        if self.form_loaded || self.busy() {
            return;
        }
        self.start_job(
            ctx,
            "Загрузка настроек…",
            || {
                let cfg = control(&["get-config"])?;
                let menu = control(&["link-menu", "status"]).unwrap_or(Value::Null);
                Ok(json!({
                    "config": cfg,
                    "linkMenuEnabled": menu.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                }))
            },
            |app, result| match result {
                Ok(value) => {
                    let cfg = value.get("config").cloned().unwrap_or(Value::Null);
                    let mut form = SettingsForm::from_value(&cfg);
                    let menu_enabled = value
                        .get("linkMenuEnabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    form.dolphin = menu_enabled;
                    if let Ok(tab) = std::env::var("YANDEX_RCLONE_GUI_SETTINGS_TAB") {
                        form.tab = match tab.as_str() {
                            "conflicts" => crate::settings::SettingsTab::Conflicts,
                            "safety" => crate::settings::SettingsTab::Safety,
                            "excludes" => crate::settings::SettingsTab::Excludes,
                            "notifications" => crate::settings::SettingsTab::Notifications,
                            "links" => crate::settings::SettingsTab::Links,
                            "integration" => crate::settings::SettingsTab::Integration,
                            "advanced" => crate::settings::SettingsTab::Advanced,
                            _ => crate::settings::SettingsTab::Main,
                        };
                    }
                    app.settings_initial_autostart = form.autostart;
                    app.settings_initial_link_menu = menu_enabled;
                    let rclone = cfg
                        .get("rclone")
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                        .unwrap_or("не найден");
                    let config_path = cfg
                        .get("configPath")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let log_path = cfg
                        .get("logPath")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    app.settings_info = format!(
                        "rclone: {rclone}\nНастройки: {config_path}\nЖурнал: {log_path}"
                    );
                    app.settings_baseline_patch = Some(form.to_config_patch());
                    app.settings_baseline_form = Some(form.clone());
                    app.form = form;
                    app.form_loaded = true;
                }
                Err(err) => app.error = Some(format!("Не удалось загрузить настройки: {err}")),
            },
        );
    }

    fn save_settings(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        if self.form.local_root.trim().is_empty() {
            self.error = Some("Укажите локальный каталог синхронизации.".into());
            return;
        }
        let patch = self.form.to_config_patch();
        let payload = match serde_json::to_string(&patch) {
            Ok(value) => value,
            Err(err) => {
                self.error = Some(format!("Не удалось собрать настройки: {err}"));
                return;
            }
        };
        let autostart_change = if self.form.autostart != self.settings_initial_autostart {
            Some(self.form.autostart)
        } else {
            None
        };
        let link_change = if self.form.dolphin != self.settings_initial_link_menu {
            Some(self.form.dolphin)
        } else {
            None
        };
        self.start_job(
            ctx,
            "Сохранение настроек…",
            move || {
                control(&["set-config", &payload])?;
                if let Some(on) = autostart_change {
                    control(&["autostart", if on { "on" } else { "off" }])?;
                }
                if let Some(on) = link_change {
                    control(&["link-menu", if on { "on" } else { "off" }])?;
                }
                Ok(json!({"ok": true}))
            },
            |app, result| match result {
                Ok(_) => {
                    app.settings_initial_autostart = app.form.autostart;
                    app.settings_initial_link_menu = app.form.dolphin;
                    app.settings_baseline_patch = Some(app.form.to_config_patch());
                    app.settings_baseline_form = Some(app.form.clone());
                    app.message = "Настройки сохранены. Применятся со следующего прохода.".into();
                    app.error = None;
                }
                Err(err) => app.error = Some(format!("Не удалось сохранить настройки: {err}")),
            },
        );
    }

    fn settings_dirty(&self) -> bool {
        self.settings_baseline_patch
            .as_ref()
            .map(|baseline| baseline != &self.form.to_config_patch())
            .unwrap_or(false)
    }

    fn reset_settings(&mut self) {
        if let Some(baseline) = self.settings_baseline_form.clone() {
            self.settings_initial_autostart = baseline.autostart;
            self.settings_initial_link_menu = baseline.dolphin;
            self.form = baseline;
            self.message = "Изменения сброшены.".into();
            self.error = None;
        }
    }

    fn drain_status(&mut self) {
        while let Ok(update) = self.status_rx.try_recv() {
            if update.status.is_object() {
                self.status = update.status;
            }
            if update.update.is_object() {
                self.update_state = update.update;
            }
        }
        if !self.folders_initialized {
            if let Some(items) = self.status.get("folders").and_then(Value::as_array) {
                self.selected = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
                self.folders_initialized = true;
            }
        }
        if !self.folders_loaded {
            if let Some(items) = self.status.get("cloudFolders").and_then(Value::as_array) {
                let list: Vec<String> = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
                if !list.is_empty() {
                    self.cloud_folders = list;
                    self.folder_tree = build_tree(&self.cloud_folders);
                    self.folders_loaded = true;
                }
            }
        }
    }

    fn status_state(&self) -> String {
        self.status
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    fn status_state_text(&self) -> String {
        let text = self
            .status
            .get("stateText")
            .and_then(Value::as_str)
            .unwrap_or("");
        if text.is_empty() {
            match self.status_state().as_str() {
                "idle" => "Ожидание изменений".into(),
                "syncing" => "Синхронизация".into(),
                "paused" => "Пауза".into(),
                "error" => "Ошибка".into(),
                "offline" => "Нет связи".into(),
                "stopped" => "Остановлено".into(),
                "needs-resync" => "Нужен resync".into(),
                "missing" => "Папка не найдена".into(),
                other => other.to_string(),
            }
        } else {
            text.to_string()
        }
    }

    // ---------- вкладки ----------

    fn ui_status(&mut self, ui: &mut egui::Ui) {
        let state = self.status_state();
        let state_text = self.status_state_text();
        let color = match state.as_str() {
            "error" | "offline" => egui::Color32::from_rgb(200, 70, 70),
            "paused" | "stopped" => egui::Color32::from_rgb(190, 140, 40),
            "syncing" => egui::Color32::from_rgb(60, 130, 200),
            _ => egui::Color32::from_rgb(60, 170, 90),
        };
        ui.horizontal(|ui| {
            ui.heading("Яндекс.Диск");
            ui.add_space(8.0);
            ui.colored_label(color, egui::RichText::new(&state_text).strong());
        });
        let folder = str_value(&self.status, "folder");
        let detail = str_value(&self.status, "detail");
        if !detail.is_empty() {
            ui.label(detail);
        }
        if !folder.is_empty() {
            ui.label(format!("Папка: {folder}"));
        }
        if state == "syncing" {
            if let Some(percent) = self.status.get("percent").and_then(Value::as_f64) {
                ui.add(egui::ProgressBar::new((percent / 100.0) as f32).show_percentage());
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Идёт обход файлов…");
                });
            }
            if let (Some(done), Some(total)) = (
                u64_value(&self.status, "foldersDone"),
                u64_value(&self.status, "foldersTotal"),
            ) {
                ui.label(format!("Папок обработано: {done} из {total}"));
            }
        }
        let last_ok = str_value(&self.status, "lastOk");
        if !last_ok.is_empty() {
            ui.label(format!("Последняя успешная: {}", short_time(&last_ok)));
        }
        if let Some(quota) = self.status.get("quota").and_then(Value::as_object) {
            if let Some(free) = quota.get("free").and_then(Value::as_f64) {
                ui.label(format!("Свободно в облаке: {}", fmt_bytes(free)));
            }
        }
        let last_error = str_value(&self.status, "lastError");
        if !last_error.is_empty() {
            ui.colored_label(
                egui::Color32::from_rgb(200, 70, 70),
                format!("Ошибка: {last_error}"),
            );
        }
        let conflicts = u64_value(&self.status, "conflictCount").unwrap_or(0);
        let skipped = self
            .status
            .get("skipped")
            .and_then(Value::as_array)
            .map(|items| items.len() as u64)
            .unwrap_or(0);
        if conflicts > 0 || skipped > 0 {
            ui.label(format!("Конфликты: {conflicts} · пропущенные: {skipped}"));
        }

        ui.separator();
        let ctx = ui.ctx().clone();
        let busy = self.busy();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Синхронизировать сейчас"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Синхронизация…",
                    vec!["sync".into()],
                    "Синхронизация запущена.",
                );
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Завершить и передать"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Передача…",
                    vec!["handoff".into()],
                    "Синхронизирую изменения.",
                );
            }
            let paused = self
                .status
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || state == "paused";
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(if paused {
                        "Продолжить"
                    } else {
                        "Пауза"
                    }),
                )
                .clicked()
            {
                if paused {
                    self.spawn_action(
                        &ctx,
                        "Продолжение…",
                        vec!["resume".into()],
                        "Синхронизация продолжена.",
                    );
                } else {
                    self.spawn_action(
                        &ctx,
                        "Пауза…",
                        vec!["pause".into()],
                        "Синхронизация на паузе.",
                    );
                }
            }
            if state == "stopped"
                && ui
                    .add_enabled(!busy, egui::Button::new("Запустить службу"))
                    .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Запуск службы…",
                    vec!["start".into()],
                    "Служба запущена.",
                );
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Пересинхронизировать все папки"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Полная пересинхронизация…",
                    vec!["resync".into()],
                    "Запущена полная пересинхронизация всех папок.",
                );
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Повторить пропущенные"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Повтор пропущенных…",
                    vec!["retry-skipped".into()],
                    "Список пропущенных очищен.",
                );
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Открыть папку"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Открытие папки…",
                    vec!["open-folder".into()],
                    "Папка открыта.",
                );
            }
            if ui.add_enabled(!busy, egui::Button::new("Журнал")).clicked() {
                self.spawn_action(
                    &ctx,
                    "Открытие журнала…",
                    vec!["open-log".into()],
                    "Журнал открыт.",
                );
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Облако в браузере"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Открытие сайта…",
                    vec!["open-web".into()],
                    "Открыто в браузере.",
                );
            }
            if ui
                .add_enabled(!busy, egui::Button::new("Перезапустить службу"))
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Перезапуск службы…",
                    vec!["restart".into()],
                    "Служба перезапущена.",
                );
            }
        });
    }

    fn ui_folders(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.label(
            "Отметьте папки облака, которые нужно синхронизировать. Вложенные папки тоже доступны.",
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.busy(), egui::Button::new("Обновить из облака"))
                .clicked()
            {
                self.refresh_folders(&ctx);
            }
            if self.folders_loaded {
                if ui.button("Выбрать все").clicked() {
                    self.selected.clear();
                    tree::select_all(&mut self.selected, &self.folder_tree);
                }
                if ui.button("Снять все").clicked() {
                    self.selected.clear();
                }
            }
            ui.label(format!("Отмечено папок: {}", self.selected.len()));
        });
        if self.folders_loaded {
            ui.horizontal(|ui| {
                ui.label("Поиск по папкам:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.folder_filter)
                        .desired_width(280.0)
                        .hint_text("часть названия"),
                );
                if !self.folder_filter.is_empty() && ui.button("Сбросить").clicked() {
                    self.folder_filter.clear();
                }
            });
            let filter = self.folder_filter.trim().to_lowercase();
            let mut toggled: Option<(String, bool)> = None;
            let mut lazy_request: Option<String> = None;
            let mut expand_changed: Option<String> = None;
            egui::ScrollArea::vertical()
                .id_salt("panel-folder-tree")
                .max_height(420.0)
                .show(ui, |ui| {
                    render_folder_nodes(
                        ui,
                        &self.folder_tree,
                        0,
                        &self.selected,
                        &self.expanded,
                        &self.lazy_empty,
                        &filter,
                        !self.busy(),
                        &mut toggled,
                        &mut lazy_request,
                        &mut expand_changed,
                    );
                });
            if let Some(path) = expand_changed {
                if !self.expanded.remove(&path) {
                    self.expanded.insert(path);
                }
            }
            if let Some((path, checked)) = toggled {
                self.set_folder_checked(&ctx, &path, checked);
            }
            if let Some(path) = lazy_request {
                self.expanded.insert(path.clone());
                if !self.busy() {
                    self.load_subfolders(&ctx, path);
                }
            }
        } else {
            ui.add_space(8.0);
            ui.label("Список папок ещё не загружен. Нажмите «Обновить из облака» — полный обход может занять несколько минут.");
        }
    }

    fn ui_conflicts(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let conflicts = self
            .status
            .get("conflicts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let count = u64_value(&self.status, "conflictCount")
            .map(|value| value as usize)
            .unwrap_or(conflicts.len());
        ui.horizontal(|ui| {
            ui.heading(format!("Конфликты: {count}"));
            if count > 0
                && ui
                    .add_enabled(!self.busy(), egui::Button::new("Очистить список"))
                    .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Очистка конфликтов…",
                    vec!["clear-conflicts".into()],
                    "Список конфликтов очищен.",
                );
            }
        });
        if conflicts.is_empty() {
            ui.label("Конфликтов нет.");
            return;
        }
        let busy = self.busy();
        egui::ScrollArea::vertical()
            .id_salt("panel-conflicts")
            .max_height(430.0)
            .show(ui, |ui| {
                for entry in conflicts.iter().rev() {
                    let folder = entry.get("folder").and_then(Value::as_str).unwrap_or("");
                    let relative = entry.get("path").and_then(Value::as_str).unwrap_or("");
                    let message = entry.get("message").and_then(Value::as_str).unwrap_or("");
                    let time = entry.get("time").and_then(Value::as_str).unwrap_or("");
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        let title = if relative.is_empty() {
                            folder.to_string()
                        } else {
                            format!("{folder}: {relative}")
                        };
                        ui.colored_label(egui::Color32::from_rgb(200, 70, 70), title);
                        wind_label(ui, message);
                        if !time.is_empty() {
                            ui.small(short_time(time));
                        }
                        ui.horizontal(|ui| {
                            let can_act = !folder.is_empty() && !relative.is_empty() && !busy;
                            if ui
                                .add_enabled(can_act, egui::Button::new("Открыть папку"))
                                .clicked()
                            {
                                self.spawn_action(
                                    &ctx,
                                    "Открытие папки конфликта…",
                                    vec![
                                        "open-conflict".into(),
                                        folder.to_string(),
                                        relative.to_string(),
                                    ],
                                    "Папка открыта.",
                                );
                            }
                            if ui
                                .add_enabled(can_act, egui::Button::new("Удалить копию"))
                                .clicked()
                            {
                                self.confirm_delete_conflict =
                                    Some((folder.to_string(), relative.to_string()));
                            }
                            if ui
                                .add_enabled(can_act, egui::Button::new("Скрыть"))
                                .clicked()
                            {
                                self.spawn_action(
                                    &ctx,
                                    "Скрытие конфликта…",
                                    vec![
                                        "dismiss-conflict".into(),
                                        folder.to_string(),
                                        relative.to_string(),
                                    ],
                                    "Конфликт скрыт из списка.",
                                );
                            }
                        });
                    });
                }
            });
    }

    fn ui_skipped(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let skipped = self
            .status
            .get("skipped")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.heading(format!("Пропущенные файлы: {}", skipped.len()));
            if !skipped.is_empty()
                && ui
                    .add_enabled(!self.busy(), egui::Button::new("Повторить"))
                    .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Повтор пропущенных…",
                    vec!["retry-skipped".into()],
                    "Список пропущенных очищен, файлы будут проверены заново.",
                );
            }
        });
        if skipped.is_empty() {
            ui.label("Пропущенных файлов нет.");
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("panel-skipped")
            .max_height(430.0)
            .show(ui, |ui| {
                for entry in &skipped {
                    let folder = entry.get("folder").and_then(Value::as_str).unwrap_or("");
                    let path = entry.get("path").and_then(Value::as_str).unwrap_or("");
                    let count = entry.get("count").and_then(Value::as_u64).unwrap_or(0);
                    let last_error = entry.get("lastError").and_then(Value::as_str).unwrap_or("");
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.label(format!("{folder}: {path}"));
                        if count > 0 {
                            ui.small(format!("Неудачных попыток: {count}"));
                        }
                        if !last_error.is_empty() {
                            ui.small(last_error);
                        }
                    });
                }
            });
    }

    fn ui_updates(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let current = {
            let value = str_value(&self.update_state, "current");
            if value.is_empty() {
                env!("CARGO_PKG_VERSION").to_string()
            } else {
                value
            }
        };
        let latest = str_value(&self.update_state, "latest");
        let available = self
            .update_state
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let status = str_value(&self.update_state, "status");
        let message = str_value(&self.update_state, "message");
        let error = str_value(&self.update_state, "error");
        let busy_state = matches!(
            status.as_str(),
            "starting" | "downloading" | "verifying" | "installing"
        );
        let update_busy = self
            .update_state
            .get("busy")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || busy_state;

        ui.heading("Обновления");
        ui.label(format!("Установлена версия: {current}"));
        if !latest.is_empty() {
            ui.label(format!("Последняя версия: {latest}"));
        }
        let checked = str_value(&self.update_state, "checkedAt");
        if !checked.is_empty() {
            ui.small(format!("Проверено: {}", short_time(&checked)));
        }
        ui.add_space(6.0);
        if available {
            ui.colored_label(
                egui::Color32::from_rgb(200, 150, 40),
                format!("Доступно обновление {latest}."),
            );
        } else if !latest.is_empty() && !update_busy {
            ui.colored_label(
                egui::Color32::from_rgb(60, 170, 90),
                "Установлена последняя версия.",
            );
        }
        if update_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(match status.as_str() {
                    "starting" => "Запуск обновления…",
                    "downloading" => "Скачивание обновления…",
                    "verifying" => "Проверка контрольной суммы…",
                    "installing" => "Установка…",
                    _ => "Выполняется…",
                });
            });
        }
        if !message.is_empty() {
            ui.label(message);
        }
        if !error.is_empty() {
            ui.colored_label(egui::Color32::from_rgb(200, 70, 70), error);
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.busy() && !update_busy,
                    egui::Button::new("Проверить обновления"),
                )
                .clicked()
            {
                self.spawn_action(
                    &ctx,
                    "Проверка обновлений…",
                    vec!["check-update".into(), "--force".into()],
                    "Проверка обновлений завершена.",
                );
            }
            if available
                && ui
                    .add_enabled(
                        !self.busy() && !update_busy,
                        egui::Button::new(format!("Скачать и установить {latest}…")),
                    )
                    .clicked()
            {
                self.confirm_update = true;
            }
        });
        ui.add_space(8.0);
        if let Some(url) = self
            .update_state
            .get("htmlUrl")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        {
            ui.horizontal(|ui| {
                ui.label("Страница релиза:");
                ui.hyperlink_to(url, url);
            });
        }
        ui.label("Установка идёт только по подтверждению. Настройки и история синхронизации сохраняются.");
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.form_loaded {
            let p = theme::palette(self.dark);
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.spinner();
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Загрузка настроек…")
                        .size(14.0)
                        .color(p.muted),
                );
            });
            return;
        }
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(184.0, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.form.ui_sidebar(ui);
                },
            );
            ui.add_space(10.0);
            let right_width = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(right_width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let content_width = ui.available_width();
                    egui::ScrollArea::vertical()
                        .id_salt(("panel-settings-modern", self.form.tab.label()))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let width = (content_width - 8.0).max(220.0);
                            ui.set_min_width(width);
                            ui.set_max_width(width);
                            self.form.ui_content(ui);
                            ui.add_space(14.0);
                            let busy = self.busy();
                            let info = self.settings_info.clone();
                            let mut action: Option<(&'static str, &'static str, &'static str)> =
                                None;
                            theme::card(
                                ui,
                                "Служба и обслуживание",
                                "Быстрые действия синхронизации и диагностики.",
                                |ui| {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                theme::button(
                                                    ui,
                                                    "Перезапустить службу",
                                                    ButtonKind::Secondary,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            action = Some((
                                                "Перезапуск службы…",
                                                "restart",
                                                "Служба перезапущена.",
                                            ));
                                        }
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                theme::button(
                                                    ui,
                                                    "Пересинхронизировать",
                                                    ButtonKind::Secondary,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            action = Some((
                                                "Полная пересинхронизация…",
                                                "resync",
                                                "Запущена полная пересинхронизация всех папок.",
                                            ));
                                        }
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                theme::button(
                                                    ui,
                                                    "Повторить пропущенные",
                                                    ButtonKind::Secondary,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            action = Some((
                                                "Повтор пропущенных…",
                                                "retry-skipped",
                                                "Список пропущенных очищен.",
                                            ));
                                        }
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                theme::button(
                                                    ui,
                                                    "Открыть журнал",
                                                    ButtonKind::Secondary,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            action = Some((
                                                "Открытие журнала…",
                                                "open-log",
                                                "Журнал открыт.",
                                            ));
                                        }
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                theme::button(
                                                    ui,
                                                    "Открыть папку",
                                                    ButtonKind::Secondary,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            action = Some((
                                                "Открытие папки…",
                                                "open-folder",
                                                "Папка открыта.",
                                            ));
                                        }
                                    });
                                    if !info.is_empty() {
                                        ui.add_space(10.0);
                                        ui.separator();
                                        ui.add_space(4.0);
                                        let p = theme::palette(ui.visuals().dark_mode);
                                        ui.label(
                                            egui::RichText::new(&info).size(11.5).color(p.muted),
                                        );
                                    }
                                },
                            );
                            if let Some((label, command, ok_message)) = action {
                                self.spawn_action(&ctx, label, vec![command.into()], ok_message);
                            }
                        });
                },
            );
        });
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        #[derive(Clone)]
        enum ModalAction {
            UncheckLeave(String),
            UncheckDelete(String),
            UncheckCancel,
            DeleteConflict(String, String),
            ConfirmUpdate,
            CancelUpdate,
        }
        let mut action: Option<ModalAction> = None;

        if let Some((folder, local_path)) = self.pending_uncheck.clone() {
            egui::Window::new("Отключить папку?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Папка «{folder}» будет отключена от синхронизации."
                    ));
                    wind_label(ui, &format!("Локальная копия: {local_path}"));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Оставить").clicked() {
                            action = Some(ModalAction::UncheckLeave(folder.clone()));
                        }
                        if ui.button("Удалить").clicked() {
                            action = Some(ModalAction::UncheckDelete(folder.clone()));
                        }
                        if ui.button("Отмена").clicked() {
                            action = Some(ModalAction::UncheckCancel);
                        }
                    });
                });
        }

        if let Some((folder, relative)) = self.confirm_delete_conflict.clone() {
            egui::Window::new("Удалить копии конфликта?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("Удалить локальные копии конфликта для «{relative}»?"));
                    wind_label(ui, "Будут удалены файлы вида файл.conflict1/2 рядом с этим файлом. Исходный файл не тронется.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Удалить").clicked() {
                            action = Some(ModalAction::DeleteConflict(
                                folder.clone(),
                                relative.clone(),
                            ));
                        }
                        if ui.button("Отмена").clicked() {
                            action = Some(ModalAction::CancelUpdate);
                        }
                    });
                });
        }

        if self.confirm_update {
            let latest = str_value(&self.update_state, "latest");
            egui::Window::new("Установить обновление?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Скачать и установить версию {latest}? Установка займёт несколько секунд, программа перезапустится."
                    ));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Установить").clicked() {
                            action = Some(ModalAction::ConfirmUpdate);
                        }
                        if ui.button("Отмена").clicked() {
                            action = Some(ModalAction::CancelUpdate);
                        }
                    });
                });
        }

        match action {
            Some(ModalAction::UncheckLeave(folder)) => {
                self.pending_uncheck = None;
                self.apply_uncheck(ctx, &folder, "off");
            }
            Some(ModalAction::UncheckDelete(folder)) => {
                self.pending_uncheck = None;
                self.apply_uncheck(ctx, &folder, "off-delete");
            }
            Some(ModalAction::UncheckCancel) => {
                self.pending_uncheck = None;
            }
            Some(ModalAction::DeleteConflict(folder, relative)) => {
                self.confirm_delete_conflict = None;
                self.spawn_action(
                    ctx,
                    "Удаление копий конфликта…",
                    vec!["delete-conflict".into(), folder, relative],
                    "Копии конфликта удалены.",
                );
            }
            Some(ModalAction::ConfirmUpdate) => {
                self.confirm_update = false;
                self.spawn_action(
                    ctx,
                    "Запуск установки обновления…",
                    vec!["update".into(), "--yes".into()],
                    "Обновление запущено. Программа перезапустится автоматически.",
                );
            }
            Some(ModalAction::CancelUpdate) => {
                self.confirm_delete_conflict = None;
                self.confirm_update = false;
            }
            None => {}
        }
    }
}

fn wind_label(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap());
}

fn matches_filter(node: &Node, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    if node.path.to_lowercase().contains(filter) {
        return true;
    }
    node.children
        .values()
        .any(|child| matches_filter(child, filter))
}

#[allow(clippy::too_many_arguments)]
fn render_folder_nodes(
    ui: &mut egui::Ui,
    node: &Node,
    depth: usize,
    selected: &std::collections::BTreeSet<String>,
    expanded: &std::collections::BTreeSet<String>,
    lazy_empty: &std::collections::BTreeSet<String>,
    filter: &str,
    enabled: bool,
    toggled: &mut Option<(String, bool)>,
    lazy_request: &mut Option<String>,
    expand_changed: &mut Option<String>,
) {
    for child in node.children.values() {
        if !matches_filter(child, filter) {
            continue;
        }
        let has_children = !child.children.is_empty();
        let is_expanded = expanded.contains(&child.path) || !filter.is_empty();
        let can_lazy = !has_children && !lazy_empty.contains(&child.path);
        let state = tree::state_for(selected, &child.path);
        let implicit = state == tree::Tri::All && !selected.contains(&child.path);

        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 14.0);
            if has_children || can_lazy {
                let arrow = if is_expanded { "-" } else { "+" };
                if ui
                    .add(
                        egui::Button::new(arrow)
                            .frame(false)
                            .min_size(egui::vec2(16.0, 16.0)),
                    )
                    .clicked()
                {
                    if !is_expanded {
                        if can_lazy {
                            *lazy_request = Some(child.path.clone());
                        } else {
                            *expand_changed = Some(child.path.clone());
                        }
                    } else if has_children {
                        *expand_changed = Some(child.path.clone());
                    }
                }
            } else {
                ui.add_space(18.0);
            }
            let mut checked = state == tree::Tri::All;
            let response = ui.add_enabled(
                enabled && !implicit,
                egui::Checkbox::without_text(&mut checked).indeterminate(state == tree::Tri::Some),
            );
            if response.clicked() {
                *toggled = Some((child.path.clone(), state != tree::Tri::All));
            }
            ui.label(&child.name);
        });

        if is_expanded && has_children {
            render_folder_nodes(
                ui,
                child,
                depth + 1,
                selected,
                expanded,
                lazy_empty,
                filter,
                enabled,
                toggled,
                lazy_request,
                expand_changed,
            );
        }
    }
}

impl eframe::App for PanelApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_jobs();
        self.drain_status();

        if self.theme_mode == ThemeMode::Auto && Instant::now() >= self.next_theme_check {
            self.next_theme_check = Instant::now() + Duration::from_secs(2);
            let dark = theme::system_is_dark();
            if dark != self.dark {
                self.dark = dark;
                theme::apply(&ctx, dark);
            }
        }

        // Если открыта вкладка настроек — подгружаем форму.
        if self.tab == PanelTab::Settings {
            self.load_settings(&ctx);
        }

        egui::Panel::top("panel-tabs").show(ui, |ui| {
            let p = theme::palette(self.dark);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Яндекс.Диск").size(19.0).color(p.text));
                if !self.job_label.is_empty() {
                    ui.add_space(6.0);
                    ui.spinner();
                    ui.label(
                        egui::RichText::new(&self.job_label)
                            .size(12.0)
                            .color(p.muted),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut mode = self.theme_mode;
                    if let Some(selected) = theme::segmented(ui, &ThemeMode::all(), mode) {
                        mode = selected;
                        self.theme_mode = mode;
                        theme::save_mode(mode);
                        self.dark = theme::is_dark(mode);
                        theme::apply(&ctx, self.dark);
                    }
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Тема").size(12.0).color(p.muted));
                });
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let conflict_count = u64_value(&self.status, "conflictCount").unwrap_or(0);
                let skipped_count = self
                    .status
                    .get("skipped")
                    .and_then(Value::as_array)
                    .map(|items| items.len() as u64)
                    .unwrap_or(0);
                let update_available = self
                    .update_state
                    .get("available")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let tabs = [
                    (PanelTab::Status, "Статус".to_string()),
                    (PanelTab::Folders, "Папки".to_string()),
                    (
                        PanelTab::Conflicts,
                        if conflict_count > 0 {
                            format!("Конфликты ({conflict_count})")
                        } else {
                            "Конфликты".to_string()
                        },
                    ),
                    (
                        PanelTab::Skipped,
                        if skipped_count > 0 {
                            format!("Пропущенные ({skipped_count})")
                        } else {
                            "Пропущенные".to_string()
                        },
                    ),
                    (
                        PanelTab::Updates,
                        if update_available {
                            "Обновления •".to_string()
                        } else {
                            "Обновления".to_string()
                        },
                    ),
                    (PanelTab::Settings, "Настройки".to_string()),
                ];
                for (tab, label) in tabs {
                    if theme::tab_pill(ui, &label, self.tab == tab).clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(2.0);
                }
            });
            ui.add_space(8.0);
        });

        if self.tab == PanelTab::Settings && self.form_loaded {
            let dirty = self.settings_dirty();
            let busy = self.busy();
            let mut do_save = false;
            let mut do_reset = false;
            egui::Panel::bottom("settings-footer").show(ui, |ui| {
                let p = theme::palette(ui.visuals().dark_mode);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let (text, color) = if dirty {
                        ("● Есть несохранённые изменения", p.warning)
                    } else {
                        ("● Все изменения сохранены", p.muted)
                    };
                    ui.label(egui::RichText::new(text).size(12.0).color(color));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled_ui(dirty && !busy, |ui| {
                                theme::button(ui, "Сохранить настройки", ButtonKind::Primary)
                            })
                            .inner
                            .clicked()
                        {
                            do_save = true;
                        }
                        ui.add_space(6.0);
                        if ui
                            .add_enabled_ui(dirty && !busy, |ui| {
                                theme::button(ui, "Сбросить", ButtonKind::Secondary)
                            })
                            .inner
                            .clicked()
                        {
                            do_reset = true;
                        }
                    });
                });
                ui.add_space(6.0);
            });
            if do_reset {
                self.reset_settings();
            }
            if do_save {
                self.save_settings(&ctx);
            }
        }

        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(error) = self.error.clone() {
                theme::error_callout(ui, &format!("Ошибка: {error}"));
                ui.add_space(6.0);
            }
            if !self.message.is_empty() {
                theme::success_callout(ui, &self.message);
                ui.add_space(6.0);
            }
            match self.tab {
                PanelTab::Status => self.ui_status(ui),
                PanelTab::Folders => self.ui_folders(ui),
                PanelTab::Conflicts => self.ui_conflicts(ui),
                PanelTab::Skipped => self.ui_skipped(ui),
                PanelTab::Updates => self.ui_updates(ui),
                PanelTab::Settings => self.ui_settings(ui),
            }
        });

        self.show_modals(&ctx);
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([940.0, 740.0])
            .with_min_inner_size([780.0, 560.0]),
        // wgpu: на Windows OpenGL/glow-рендерер eframe 0.38 даёт утечку
        // памяти при периодической перерисовке окна.
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "Яндекс.Диск — панель управления",
        options,
        Box::new(|cc| Ok(Box::new(PanelApp::new(cc)))),
    )
}
