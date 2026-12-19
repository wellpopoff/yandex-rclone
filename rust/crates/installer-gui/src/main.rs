//! Пошаговый GUI-мастер установки/обновления/настройки yandex-rclone.
//!
//! Установка и удаление выполняются Rust-движком `yandex-rclone-installer`
//! по протоколу `--stage ... --json`. Настройки читаются/пишутся через
//! `yandex-rclone-control` (get-config / set-config).

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod oauth;
mod panel;
mod settings;
mod theme;
mod tree;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{json, Value};

use yandex_rclone_core::config::Config;
use yandex_rclone_core::paths;
use yandex_rclone_core::platform;

use oauth::{OAuthEvent, OAuthJob};
use settings::{SettingsForm, SettingsTab};
use tree::{build_tree, selected_paths, show_flat};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Install,
    Update,
    Configure,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Welcome,
    Check,
    Connect,
    Local,
    Folders,
    Options,
    Summary,
    Progress,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Check,
    Folders,
    Install,
    Uninstall,
    ConfigLoad,
    ConfigSave,
    PostSettings,
    Autostart,
    Action,
}

enum JobEvent {
    Line(String),
    Done(i32),
}

struct App {
    installer: String,
    payload: String,
    payload_sha: String,
    prefix: String,
    home: String,
    version: String,
    installed: Option<Value>,
    mode: Mode,
    page: Page,
    nav: Vec<Page>,

    check: Option<Value>,
    access_ok: Option<bool>,

    oauth_job: Option<OAuthJob>,
    oauth_url: String,
    oauth_log: Vec<String>,
    manual_token: String,

    local_root: String,
    folders_text: String,
    folders_list: Vec<String>,
    folder_tree: tree::Node,
    selected: BTreeSet<String>,
    expanded: BTreeSet<String>,
    loaded_parents: BTreeSet<String>,
    folder_filter: String,
    folders_loaded: bool,
    folders_loading: bool,
    folders_loading_parent: Option<String>,

    form: SettingsForm,
    form_loaded: bool,

    pending_autostart: Option<bool>,

    job: Option<JobKind>,
    rx: Option<Receiver<JobEvent>>,
    busy: bool,
    log: Vec<String>,
    message: String,
    error: Option<String>,
    purge_data: bool,
}

fn main() -> eframe::Result {
    // Inno Setup запускает мастер как
    //   YandexDiskConfigurator.exe --payload {app} --prefix {app}
    // или панель из трея:
    //   YandexDiskConfigurator.exe --panel [--tab folders|conflicts|...]
    // Раньше аргументы игнорировались и payload определялся неверно.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--panel") {
        return panel::run();
    }
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--payload" if index + 1 < args.len() => {
                std::env::set_var("YANDEX_RCLONE_PAYLOAD", &args[index + 1]);
                index += 2;
            }
            "--prefix" if index + 1 < args.len() => {
                std::env::set_var("YANDEX_RCLONE_PREFIX", &args[index + 1]);
                index += 2;
            }
            "--payload-sha" if index + 1 < args.len() => {
                std::env::set_var("YANDEX_RCLONE_PAYLOAD_SHA", &args[index + 1]);
                index += 2;
            }
            other => {
                let _ = other;
                index += 1;
            }
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 840.0])
            .with_min_inner_size([820.0, 680.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "Яндекс.Диск — установка и настройки",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

fn build_nav(mode: Mode) -> Vec<Page> {
    match mode {
        Mode::Install | Mode::Update => vec![
            Page::Check,
            Page::Connect,
            Page::Local,
            Page::Folders,
            Page::Options,
            Page::Summary,
        ],
        Mode::Configure => vec![Page::Local, Page::Folders, Page::Options, Page::Summary],
    }
}

fn page_title(page: Page) -> &'static str {
    match page {
        Page::Welcome => "Добро пожаловать",
        Page::Check => "Проверка системы",
        Page::Connect => "Подключение к Яндекс.Диску",
        Page::Local => "Локальная папка",
        Page::Folders => "Папки синхронизации",
        Page::Options => "Параметры",
        Page::Summary => "Итог",
        Page::Progress => "Выполняется…",
        Page::Done => "Готово",
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let dark = theme::is_dark(theme::load_mode());
        theme::apply(&cc.egui_ctx, dark);

        let prefix = std::env::var("YANDEX_RCLONE_PREFIX")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    paths::install_dir().to_string_lossy().into_owned()
                } else {
                    paths::home().to_string_lossy().into_owned()
                }
            });
        let home = paths::home().to_string_lossy().into_owned();
        let version = std::env::var("YANDEX_RCLONE_VERSION")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());

        let installed_path = installed_file(&prefix);
        let installed = std::fs::read_to_string(&installed_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let installed_version = installed
            .as_ref()
            .and_then(|value| value.get("version"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let mode = match std::env::var("YANDEX_RCLONE_GUI_MODE").ok().as_deref() {
            Some("install") => Mode::Install,
            Some("update") => Mode::Update,
            Some("configure") => Mode::Configure,
            _ => {
                if installed.is_none() {
                    Mode::Install
                } else if installed_version == version {
                    Mode::Configure
                } else {
                    Mode::Update
                }
            }
        };

        let start_page = match std::env::var("YANDEX_RCLONE_GUI_PAGE").ok().as_deref() {
            Some("check") => Page::Check,
            Some("connect") => Page::Connect,
            Some("local") => Page::Local,
            Some("folders") => Page::Folders,
            Some("options") => Page::Options,
            Some("summary") => Page::Summary,
            Some("progress") => Page::Progress,
            Some("done") => Page::Done,
            _ => Page::Welcome,
        };

        let cfg = Config::load(&config_file(&prefix));
        let mut form = SettingsForm::from_value(&json!({
            "config": serde_json::to_value(&cfg).unwrap_or(Value::Null)
        }));
        form.local_root = cfg.local_root_path().to_string_lossy().into_owned();
        if let Ok(tab) = std::env::var("YANDEX_RCLONE_GUI_SETTINGS_TAB") {
            form.tab = match tab.as_str() {
                "conflicts" => SettingsTab::Conflicts,
                "safety" => SettingsTab::Safety,
                "excludes" => SettingsTab::Excludes,
                "notifications" => SettingsTab::Notifications,
                "links" => SettingsTab::Links,
                "integration" => SettingsTab::Integration,
                "advanced" => SettingsTab::Advanced,
                _ => SettingsTab::Main,
            };
        }

        // Кэш облачных папок из прошлых запусков — чтобы дерево было доступно
        // сразу, без ожидания полного листинга. Кнопка «Обновить» его заменит.
        let mut folders_list: Vec<String> = Vec::new();
        if let Ok(text) = std::fs::read_to_string(state_file(&prefix, "cloud-folders.json")) {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) {
                folders_list = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
            }
        }
        let folders_loaded = !folders_list.is_empty();
        // Уже выбранные в конфиге папки должны быть видны в дереве даже
        // до загрузки их веток (например, при ленивой загрузке).
        for folder in &cfg.folders {
            let folder = folder.trim_matches('/').to_string();
            if !folder.is_empty() && !folders_list.iter().any(|known| known == &folder) {
                folders_list.push(folder);
            }
        }
        let folder_tree = build_tree(&folders_list);

        let mut app = Self {
            installer: installer_path(),
            payload: payload_path(),
            payload_sha: std::env::var("YANDEX_RCLONE_PAYLOAD_SHA").unwrap_or_default(),
            prefix,
            home,
            version,
            installed,
            mode,
            page: start_page,
            nav: build_nav(mode),
            check: None,
            access_ok: None,
            oauth_job: None,
            oauth_url: std::env::var("YANDEX_RCLONE_GUI_OAUTH_URL").unwrap_or_default(),
            oauth_log: Vec::new(),
            manual_token: String::new(),
            local_root: form.local_root.clone(),
            folders_text: cfg.folders.join(", "),
            folders_list,
            folder_tree,
            selected: cfg.folders.iter().cloned().collect(),
            expanded: BTreeSet::new(),
            loaded_parents: BTreeSet::new(),
            folder_filter: String::new(),
            folders_loaded,
            folders_loading: false,
            folders_loading_parent: None,
            form,
            form_loaded: false,
            pending_autostart: None,
            job: None,
            rx: None,
            busy: false,
            log: Vec::new(),
            message: String::new(),
            error: None,
            purge_data: false,
        };

        if app.mode == Mode::Configure {
            app.start_config_load(cc.egui_ctx.clone());
        } else {
            let args = app.check_args();
            app.start_installer_job(JobKind::Check, args, cc.egui_ctx.clone());
        }
        if std::env::var("YANDEX_RCLONE_GUI_OAUTH_START").is_ok() {
            app.start_oauth();
        }
        if let Ok(local) = std::env::var("YANDEX_RCLONE_GUI_LOCAL_ROOT") {
            if !local.is_empty() {
                app.local_root = local;
                app.form.local_root = app.local_root.clone();
            }
        }
        app
    }

    // ---------- команды ----------

    fn check_args(&self) -> Vec<String> {
        vec![
            "--stage".into(),
            "check".into(),
            "--json".into(),
            "--payload".into(),
            self.payload.clone(),
            "--prefix".into(),
            self.prefix.clone(),
        ]
    }

    fn folders_args(&self, parent: Option<&str>) -> Vec<String> {
        let mut args: Vec<String> = vec![
            "--stage".into(),
            "folders".into(),
            "--json".into(),
            "--payload".into(),
            self.payload.clone(),
        ];
        if let Some(parent) = parent.map(str::trim).filter(|value| !value.is_empty()) {
            args.push("--parent".into());
            args.push(parent.to_string());
        }
        args
    }

    fn install_args(&self, folders: &[String]) -> Vec<String> {
        let conflict = self.form.conflict_resolve.as_str();
        vec![
            "--stage".into(),
            "install".into(),
            "--json".into(),
            "--payload".into(),
            self.payload.clone(),
            "--payload-sha".into(),
            self.payload_sha.clone(),
            "--prefix".into(),
            self.prefix.clone(),
            "--local-root".into(),
            self.local_root.clone(),
            "--folders".into(),
            folders.join(","),
            "--interval".into(),
            self.form.interval_min.max(1).to_string(),
            "--conflict".into(),
            conflict.to_string(),
            "--autostart".into(),
            if self.form.autostart { "on" } else { "off" }.into(),
            "--panel-widget".into(),
            if self.form.panel_widget { "on" } else { "off" }.into(),
            "--dolphin".into(),
            if self.form.dolphin { "on" } else { "off" }.into(),
        ]
        .into_iter()
        .chain(if self.form.desktop_shortcut {
            vec!["--desktop-shortcut".to_string()]
        } else {
            Vec::new()
        })
        .collect()
    }

    fn uninstall_args(&self) -> Vec<String> {
        let mut args: Vec<String> = vec![
            "--stage".into(),
            "uninstall".into(),
            "--json".into(),
            "--prefix".into(),
            self.prefix.clone(),
        ];
        args.push(if self.purge_data {
            "--purge-data".into()
        } else {
            "--keep-data".into()
        });
        args
    }

    fn control_path(&self) -> String {
        if let Ok(value) = std::env::var("YANDEX_RCLONE_CONTROL") {
            if !value.is_empty() {
                return value;
            }
        }
        let payload_control = Path::new(&self.payload)
            .join("bin")
            .join("yandex-rclone-control");
        if payload_control.exists() {
            return payload_control.to_string_lossy().into_owned();
        }
        let installed = bin_file(&self.prefix, "yandex-rclone-control");
        if installed.exists() {
            return installed.to_string_lossy().into_owned();
        }
        "yandex-rclone-control".to_string()
    }

    fn control_command(&self) -> Command {
        let mut command = Command::new(self.control_path());
        if !cfg!(windows) && Path::new(&self.prefix) != Path::new(&self.home) {
            command.env("HOME", &self.prefix);
            command.env("XDG_CONFIG_HOME", Path::new(&self.prefix).join(".config"));
            command.env(
                "XDG_STATE_HOME",
                Path::new(&self.prefix).join(".local/state"),
            );
        }
        command
    }

    fn start_installer_job(&mut self, kind: JobKind, args: Vec<String>, ctx: egui::Context) {
        let installer = self.installer.clone();
        let mut command = Command::new(installer);
        command.args(&args);
        self.start_program_job(kind, &mut command, ctx);
    }

    fn start_control_job(&mut self, kind: JobKind, args: Vec<String>, ctx: egui::Context) {
        let mut command = self.control_command();
        command.args(&args);
        self.start_program_job(kind, &mut command, ctx);
    }

    fn start_program_job(&mut self, kind: JobKind, command: &mut Command, ctx: egui::Context) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.job = Some(kind);
        self.busy = true;
        self.message.clear();
        self.error = None;
        if matches!(kind, JobKind::Install | JobKind::Uninstall) {
            self.log.clear();
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(err) => {
                let _ = tx.send(JobEvent::Line(format!("не удалось запустить: {err}")));
                let _ = tx.send(JobEvent::Done(-1));
                return;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdout_done = Arc::new(AtomicBool::new(stdout.is_none()));
        let stderr_done = Arc::new(AtomicBool::new(stderr.is_none()));
        if let Some(stdout) = stdout {
            let tx_out = tx.clone();
            let ctx_out = ctx.clone();
            let done = stdout_done.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    let _ = tx_out.send(JobEvent::Line(line));
                    ctx_out.request_repaint();
                }
                done.store(true, Ordering::Relaxed);
                ctx_out.request_repaint();
            });
        }
        if let Some(stderr) = stderr {
            let tx_err = tx.clone();
            let ctx_err = ctx.clone();
            let done = stderr_done.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if !line.trim().is_empty() {
                        let _ = tx_err.send(JobEvent::Line(format!("! {line}")));
                        ctx_err.request_repaint();
                    }
                }
                done.store(true, Ordering::Relaxed);
                ctx_err.request_repaint();
            });
        }

        std::thread::spawn(move || {
            let code = child
                .wait()
                .map(|status| status.code().unwrap_or(-1))
                .unwrap_or(-1);
            // Дочерние процессы могут унаследовать stdout/stderr (Windows
            // не закрывает pipe, пока жив потомок — например, запущенный
            // установщиком sync/трей). Ждём EOF не дольше 700 мс, иначе
            // страница «Выполняется…» зависала бы после завершения процесса.
            let deadline = Instant::now() + Duration::from_millis(700);
            while Instant::now() < deadline
                && !(stdout_done.load(Ordering::Relaxed) && stderr_done.load(Ordering::Relaxed))
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = tx.send(JobEvent::Done(code));
            ctx.request_repaint();
        });
    }

    fn start_config_load(&mut self, ctx: egui::Context) {
        if self.busy {
            return;
        }
        self.start_control_job(JobKind::ConfigLoad, vec!["get-config".into()], ctx);
    }

    fn start_folders(&mut self, ctx: egui::Context) {
        self.start_folders_for(None, ctx);
    }

    fn start_folders_for(&mut self, parent: Option<String>, ctx: egui::Context) {
        if self.folders_loading || self.busy {
            return;
        }
        self.folders_loading = true;
        self.folders_loading_parent = parent.clone();
        let args = self.folders_args(parent.as_deref());
        self.start_installer_job(JobKind::Folders, args, ctx);
    }

    fn save_folder_cache(&self) {
        let path = state_file(&self.prefix, "cloud-folders.json");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut list = self.folders_list.clone();
        list.sort();
        list.dedup();
        if let Ok(text) = serde_json::to_string_pretty(&list) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    fn start_oauth(&mut self) {
        if self.oauth_job.is_some() {
            return;
        }
        self.oauth_url.clear();
        self.oauth_log.clear();
        self.manual_token.clear();
        self.error = None;
        self.message = "Ожидаю подтверждения в браузере…".into();
        self.oauth_job = Some(oauth::start_authorize());
    }

    fn apply_manual_token(&mut self) {
        let token = self.manual_token.trim().to_string();
        if token.is_empty() {
            self.error = Some("Вставьте токен, полученный на другой машине".into());
            return;
        }
        self.oauth_job = Some(oauth::apply_token(token));
        self.message = "Проверяю токен…".into();
        self.error = None;
    }

    fn start_install(&mut self, ctx: egui::Context) {
        let folders = self.chosen_folders();
        let args = self.install_args(&folders);
        self.page = Page::Progress;
        self.log.clear();
        self.start_installer_job(JobKind::Install, args, ctx);
    }

    fn start_save_config(&mut self, ctx: egui::Context) {
        let mut patch = self.form.to_config_patch();
        patch["folders"] = json!(self.chosen_folders());
        patch["localRoot"] = json!(self.local_root.trim());
        let payload = match serde_json::to_string(&patch) {
            Ok(payload) => payload,
            Err(err) => {
                self.error = Some(format!("не удалось собрать настройки: {err}"));
                return;
            }
        };
        self.pending_autostart = Some(self.form.autostart);
        self.page = Page::Progress;
        self.start_control_job(JobKind::ConfigSave, vec!["set-config".into(), payload], ctx);
    }

    fn start_post_settings(&mut self, ctx: egui::Context) {
        let mut patch = self.form.to_config_patch();
        patch["folders"] = json!(self.chosen_folders());
        patch["localRoot"] = json!(self.local_root.trim());
        patch["intervalSeconds"] = json!(self.form.interval_min.max(1) * 60);
        patch["conflictResolve"] = json!(self.form.conflict_resolve);
        let payload = serde_json::to_string(&patch).unwrap_or_else(|_| "{}".into());
        self.start_control_job(
            JobKind::PostSettings,
            vec!["set-config".into(), payload],
            ctx,
        );
    }

    fn start_action(&mut self, ctx: egui::Context, command: &str) {
        self.start_control_job(JobKind::Action, vec![command.to_string()], ctx);
    }

    // ---------- события ----------

    fn poll(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(rx) = &self.rx {
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }
        let mut done = None;
        for event in events {
            match event {
                JobEvent::Line(line) => self.handle_line(line),
                JobEvent::Done(code) => done = Some(code),
            }
        }
        if let Some(code) = done {
            self.busy = false;
            self.rx = None;
            let kind = self.job.take();
            self.on_job_done(kind, code, ctx);
        }

        let mut oauth_events = Vec::new();
        if let Some(job) = &self.oauth_job {
            while let Ok(event) = job.rx.try_recv() {
                oauth_events.push(event);
            }
        }
        for event in oauth_events {
            match event {
                OAuthEvent::Url(url) => self.oauth_url = url,
                OAuthEvent::Log(line) => self.oauth_log.push(line),
                OAuthEvent::Done(result) => {
                    self.oauth_job = None;
                    match result {
                        Ok(()) => {
                            self.access_ok = Some(true);
                            self.message = "Доступ к Яндекс.Диску настроен".into();
                            self.oauth_url.clear();
                            self.oauth_log.clear();
                            self.error = None;
                        }
                        Err(err) => {
                            self.error = Some(err);
                            self.message.clear();
                        }
                    }
                }
            }
        }
    }

    fn handle_line(&mut self, line: String) {
        let line = line.trim().to_string();
        if line.is_empty() {
            return;
        }
        if line.starts_with('{') {
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if let Some(event) = value.get("event").and_then(Value::as_str) {
                    match event {
                        "step" => self.log.push(format!(
                            "==> {}",
                            value.get("text").and_then(Value::as_str).unwrap_or("")
                        )),
                        "log" => self.log.push(
                            value
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        ),
                        "error" => self.log.push(format!(
                            "✗ {}",
                            value.get("text").and_then(Value::as_str).unwrap_or("")
                        )),
                        "folders" => {
                            if let Some(items) = value.get("items").and_then(Value::as_array) {
                                let parent = value
                                    .get("parent")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim_matches('/')
                                    .to_string();
                                let incoming: Vec<String> = items
                                    .iter()
                                    .filter_map(|item| item.as_str())
                                    .map(|item| item.trim_matches('/').to_string())
                                    .filter(|item| !item.is_empty())
                                    .collect();
                                for path in incoming {
                                    if !self.folders_list.iter().any(|known| known == &path) {
                                        self.folders_list.push(path);
                                    }
                                }
                                if !parent.is_empty() {
                                    self.loaded_parents.insert(parent.clone());
                                    self.expanded.insert(parent);
                                }
                                self.folder_tree = build_tree(&self.folders_list);
                                self.folders_loaded = true;
                                self.folders_loading = false;
                                self.folders_loading_parent = None;
                                self.error = None;
                                self.save_folder_cache();
                                self.log
                                    .push(format!("папок в облаке: {}", self.folders_list.len()));
                            }
                        }
                        "done" => self.log.push("✓ Готово".into()),
                        _ => self.log.push(line.clone()),
                    }
                    return;
                }

                match self.job {
                    Some(JobKind::Check) => {
                        self.check = Some(value);
                        self.access_ok = self
                            .check
                            .as_ref()
                            .and_then(|check| check.get("access"))
                            .and_then(Value::as_bool);
                    }
                    Some(JobKind::ConfigLoad) => {
                        self.form = SettingsForm::from_value(&value);
                        self.local_root = self.form.local_root.clone();
                        if let Some(folders) = value
                            .get("config")
                            .and_then(|config| config.get("folders"))
                            .and_then(Value::as_array)
                        {
                            self.selected = folders
                                .iter()
                                .filter_map(Value::as_str)
                                .map(ToString::to_string)
                                .collect();
                            self.folders_text =
                                self.selected.iter().cloned().collect::<Vec<_>>().join(", ");
                        }
                        self.form_loaded = true;
                        self.log.push("настройки загружены".into());
                    }
                    Some(JobKind::ConfigSave) | Some(JobKind::PostSettings) => {
                        if value.get("ok").and_then(Value::as_bool) == Some(true) {
                            self.log.push("настройки сохранены".into());
                        }
                    }
                    _ => {}
                }
                return;
            }
        }
        self.log.push(line);
    }

    fn on_job_done(&mut self, kind: Option<JobKind>, code: i32, ctx: &egui::Context) {
        match kind {
            Some(JobKind::Check) => {
                if code != 0 {
                    self.error = Some(format!("проверка завершилась с кодом {code}"));
                } else if self.check.is_none() {
                    self.error = Some("не удалось получить отчёт проверки".into());
                }
            }
            Some(JobKind::Folders) => {
                self.folders_loading = false;
                self.folders_loading_parent = None;
                if code != 0 {
                    let detail = self
                        .log
                        .iter()
                        .rev()
                        .find(|line| line.starts_with('✗'))
                        .cloned()
                        .unwrap_or_else(|| format!("код {code}"));
                    self.error = Some(format!("Не удалось получить список папок: {detail}"));
                    if !self.folders_loaded {
                        self.folders_loaded = false;
                    }
                }
            }
            Some(JobKind::ConfigLoad) => {
                if code != 0 {
                    self.error = Some(format!("не удалось загрузить настройки (код {code})"));
                }
            }
            Some(JobKind::Install) => {
                if code == 0 {
                    self.message = "Файлы установлены, применяю настройки…".into();
                    self.start_post_settings(ctx.clone());
                } else {
                    self.page = Page::Done;
                    self.error = Some(format!("установка завершилась с кодом {code}"));
                }
            }
            Some(JobKind::Uninstall) => {
                self.page = Page::Done;
                if code == 0 {
                    self.message = "Программа удалена".into();
                } else {
                    self.error = Some(format!("удаление завершилось с кодом {code}"));
                }
            }
            Some(JobKind::ConfigSave) => {
                if code == 0 {
                    if let Some(on) = self.pending_autostart.take() {
                        self.start_control_job(
                            JobKind::Autostart,
                            vec!["autostart".into(), if on { "on" } else { "off" }.into()],
                            ctx.clone(),
                        );
                    } else {
                        self.page = Page::Done;
                        self.message = "Настройки сохранены".into();
                    }
                } else {
                    self.page = Page::Done;
                    self.error = Some(format!("не удалось сохранить настройки (код {code})"));
                }
            }
            Some(JobKind::Autostart) => {
                self.page = Page::Done;
                if code == 0 {
                    self.message = "Настройки сохранены".into();
                } else {
                    self.error = Some(format!(
                        "настройки сохранены, но автозапуск не изменён (код {code})"
                    ));
                }
            }
            Some(JobKind::PostSettings) => {
                self.page = Page::Done;
                if code == 0 {
                    self.message = "Установка завершена".into();
                } else {
                    self.message = "Установка завершена".into();
                    self.error = Some(format!(
                        "файлы установлены, но дополнительные настройки не применились (код {code})"
                    ));
                }
            }
            Some(JobKind::Action) => {
                if code == 0 {
                    self.message = "Готово".into();
                } else {
                    self.error = Some(format!("команда завершилась с кодом {code}"));
                }
            }
            None => {}
        }
    }

    // ---------- навигация ----------

    fn next(&mut self, ctx: &egui::Context) {
        match self.page {
            Page::Welcome => {
                self.nav = build_nav(self.mode);
                self.page = self.nav[0];
                self.on_enter(ctx);
            }
            Page::Summary => {
                if !self.summary_valid() {
                    self.error = Some(
                        "Проверьте локальную папку, выбранные папки и доступ к облаку.".into(),
                    );
                    return;
                }
                match self.mode {
                    Mode::Configure => self.start_save_config(ctx.clone()),
                    _ => self.start_install(ctx.clone()),
                }
            }
            Page::Progress | Page::Done => {}
            _ => {
                if let Some(index) = self.nav.iter().position(|page| *page == self.page) {
                    if index + 1 < self.nav.len() {
                        self.page = self.nav[index + 1];
                        self.on_enter(ctx);
                    }
                }
            }
        }
    }

    fn back(&mut self) {
        if let Some(job) = &self.oauth_job {
            job.cancel();
        }
        self.oauth_job = None;
        match self.page {
            Page::Welcome => {}
            Page::Progress => {
                if let Some(job) = &self.oauth_job {
                    job.cancel();
                }
                self.oauth_job = None;
                self.page = Page::Summary;
            }
            Page::Done => {
                self.page = Page::Summary;
            }
            _ => {
                if let Some(index) = self.nav.iter().position(|page| *page == self.page) {
                    self.page = if index == 0 {
                        Page::Welcome
                    } else {
                        self.nav[index - 1]
                    };
                }
            }
        }
    }

    fn on_enter(&mut self, ctx: &egui::Context) {
        if self.page == Page::Folders && !self.folders_loaded && !self.folders_loading {
            self.start_folders(ctx.clone());
        }
        if self.page == Page::Options && !self.form_loaded && self.mode == Mode::Configure {
            self.start_config_load(ctx.clone());
        }
    }

    fn can_next(&self) -> bool {
        match self.page {
            Page::Welcome => true,
            Page::Check => true,
            Page::Connect => {
                self.mode == Mode::Configure
                    || self.access_ok == Some(true)
                    || self
                        .check
                        .as_ref()
                        .and_then(|check| check.get("access"))
                        .and_then(Value::as_bool)
                        == Some(true)
            }
            Page::Local => self.local_root_valid(),
            Page::Folders => !self.chosen_folders().is_empty(),
            Page::Options => self.form.interval_min >= 1,
            Page::Summary => self.summary_valid(),
            Page::Progress => false,
            Page::Done => true,
        }
    }

    fn summary_valid(&self) -> bool {
        if self.chosen_folders().is_empty() {
            return false;
        }
        if self.mode == Mode::Configure {
            return self.local_root_valid() && self.form.interval_min >= 1;
        }
        self.local_root_valid()
            && (self.access_ok == Some(true)
                || self
                    .check
                    .as_ref()
                    .and_then(|check| check.get("access"))
                    .and_then(Value::as_bool)
                    == Some(true))
    }

    fn local_root_valid(&self) -> bool {
        let value = self.local_root.trim();
        if value.is_empty() || value == "/" {
            return false;
        }
        Path::new(value) != paths::home().as_path()
    }

    fn chosen_folders(&self) -> Vec<String> {
        let mut base: Vec<String> = self.selected.iter().cloned().collect();
        if base.is_empty() {
            base = self
                .folders_text
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToString::to_string)
                .collect();
        }
        let mut set: BTreeSet<String> = BTreeSet::new();
        for path in base {
            let path = path.trim().trim_matches('/').to_string();
            if !path.is_empty() {
                set.insert(path);
            }
        }
        let mut sorted: Vec<String> = set.into_iter().collect();
        sorted.sort_by_key(|path| path.matches('/').count());
        let mut result: Vec<String> = Vec::new();
        for path in sorted {
            if !result
                .iter()
                .any(|parent| path == *parent || path.starts_with(&format!("{parent}/")))
            {
                result.push(path);
            }
        }
        result
    }

    fn total_selected_folders(&self) -> usize {
        let mut paths = selected_paths(&self.folder_tree, &self.selected);
        for path in &self.selected {
            if !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        paths.sort();
        paths.dedup();
        paths.len()
    }

    fn step_label(&self) -> String {
        if self.page == Page::Welcome {
            return "Начало".into();
        }
        if self.page == Page::Progress {
            return "Выполняется".into();
        }
        if self.page == Page::Done {
            return "Готово".into();
        }
        if let Some(index) = self.nav.iter().position(|page| *page == self.page) {
            return format!(
                "Шаг {} из {}: {}",
                index + 1,
                self.nav.len(),
                page_title(self.page)
            );
        }
        page_title(self.page).into()
    }

    fn action_label(&self) -> &'static str {
        match self.mode {
            Mode::Install => "Установить",
            Mode::Update => "Обновить",
            Mode::Configure => "Сохранить",
        }
    }

    // ---------- страницы ----------

    fn page_welcome(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(
                "Мастер шаг за шагом проверит систему, настроит доступ, выберет папки \
                 и установит синхронизацию Яндекс.Диска через rclone.",
            )
            .size(15.0),
        );
        ui.add_space(8.0);

        if let Some(installed) = &self.installed {
            let version = installed
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("?");
            let installed_at = installed
                .get("installedAt")
                .and_then(Value::as_str)
                .unwrap_or("");
            ui.group(|ui| {
                ui.label(format!("Найдена установка {version}"));
                if !installed_at.is_empty() {
                    ui.label(format!("Установлена: {installed_at}"));
                }
                ui.label(format!("Каталог: {}", self.prefix));
            });
            ui.add_space(8.0);
        }

        ui.heading("Что нужно сделать?");
        let mut mode = self.mode;
        let can_update = self.installed.is_some();
        ui.add_enabled_ui(can_update, |ui| {
            ui.radio_value(
                &mut mode,
                Mode::Update,
                "Обновить — заменить файлы, сохранив настройки и папки",
            );
        });
        ui.radio_value(
            &mut mode,
            Mode::Install,
            "Установить — поставить или восстановить программу (настройки сохраняются)",
        );
        ui.add_enabled_ui(can_update, |ui| {
            ui.radio_value(
                &mut mode,
                Mode::Configure,
                "Настроить — изменить папки и параметры без переустановки",
            );
        });
        if mode != self.mode {
            self.mode = mode;
            self.nav = build_nav(mode);
            if mode != Mode::Configure && self.check.is_none() && !self.busy {
                let args = self.check_args();
                self.start_installer_job(JobKind::Check, args, ui.ctx().clone());
            }
        }

        ui.add_space(10.0);
        ui.separator();
        ui.label(format!("Версия мастера: {}", self.version));
        ui.label(format!("Каталог установки: {}", self.prefix));
        if self.mode != Mode::Configure {
            ui.label(format!("Движок: {}", self.installer));
        }
    }

    fn page_check(&mut self, ui: &mut egui::Ui) {
        ui.label("Проверяю rclone, systemd, KDE и доступ к облаку.");
        ui.add_space(6.0);
        if let Some(check) = &self.check {
            let os = check.get("os").and_then(Value::as_str).unwrap_or("");
            let arch = check.get("arch").and_then(Value::as_str).unwrap_or("");
            ui.label(format!("{os} · {arch}"));
            if let Some(deps) = check.get("deps").and_then(Value::as_array) {
                for item in deps {
                    let ok = item.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    let title = item.get("title").and_then(Value::as_str).unwrap_or("");
                    let detail = item.get("detail").and_then(Value::as_str).unwrap_or("");
                    let text = format!("{} {title} — {detail}", if ok { "✓" } else { "✗" });
                    let color = if ok {
                        egui::Color32::from_rgb(60, 170, 90)
                    } else {
                        egui::Color32::from_rgb(200, 70, 70)
                    };
                    ui.colored_label(color, text);
                }
            }
            let service = check.get("service").and_then(Value::as_str).unwrap_or("");
            let access = check
                .get("access")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            ui.add_space(4.0);
            ui.label(format!(
                "Доступ к облаку: {} · служба: {service}",
                if access {
                    "настроен"
                } else {
                    "не настроен"
                }
            ));
        } else if self.busy && self.job == Some(JobKind::Check) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Проверяю…");
            });
        } else {
            ui.label("Отчёт ещё не получен");
        }
        if ui
            .add_enabled(!self.busy, egui::Button::new("Проверить снова"))
            .clicked()
        {
            let args = self.check_args();
            self.start_installer_job(JobKind::Check, args, ui.ctx().clone());
        }
    }

    fn page_connect(&mut self, ui: &mut egui::Ui) {
        let access_configured = self.access_ok == Some(true)
            || self
                .check
                .as_ref()
                .and_then(|check| check.get("access"))
                .and_then(Value::as_bool)
                == Some(true);

        if access_configured {
            ui.colored_label(
                egui::Color32::from_rgb(60, 170, 90),
                "✓ Доступ к Яндекс.Диску уже настроен.",
            );
            ui.label("Можно перейти дальше или перенастроить доступ.");
            ui.add_space(6.0);
        } else {
            ui.label(
                "1. Нажмите «Начать авторизацию».\n\
                 2. Откройте показанную ссылку и разрешите доступ.\n\
                 3. Дождитесь сообщения «Доступ настроен».",
            );
            ui.add_space(6.0);
        }

        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.oauth_job.is_none(),
                    egui::Button::new("Начать авторизацию"),
                )
                .clicked()
            {
                self.start_oauth();
            }
            if self.oauth_job.is_some() {
                ui.spinner();
                ui.label("Ожидаю подтверждения…");
                if ui.button("Отмена").clicked() {
                    if let Some(job) = &self.oauth_job {
                        job.cancel();
                    }
                    self.oauth_job = None;
                    self.message.clear();
                }
            }
        });

        if !self.oauth_url.is_empty() {
            ui.add_space(6.0);
            ui.label("Ссылка для браузера:");
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(&self.oauth_url).monospace())
                        .selectable(true)
                        .truncate(),
                );
                if ui.button("Скопировать").clicked() {
                    ui.ctx().copy_text(self.oauth_url.clone());
                    self.message = "Ссылка скопирована".into();
                }
                if ui.button("Открыть в браузере").clicked() {
                    platform::open_path(Path::new(&self.oauth_url));
                }
            });
        }

        if !self.oauth_log.is_empty() {
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("oauth-log")
                .max_height(90.0)
                .show(ui, |ui| {
                    for line in &self.oauth_log {
                        ui.monospace(line);
                    }
                });
        }

        ui.add_space(8.0);
        egui::CollapsingHeader::new("Браузер на другом компьютере / вставить токен вручную")
            .default_open(self.access_ok != Some(true))
            .show(ui, |ui| {
                ui.label(
                    "Запустите на машине с браузером `rclone authorize yandex`, \
                     скопируйте строку с access_token и вставьте её сюда.",
                );
                ui.horizontal(|ui| {
                    if ui.button("Вставить из буфера").clicked() {
                        if let Some(text) = platform::paste_from_clipboard() {
                            self.manual_token = text;
                        } else {
                            self.error = Some("буфер обмена пуст или недоступен".into());
                        }
                    }
                    if ui
                        .add_enabled(
                            self.oauth_job.is_none() && !self.manual_token.trim().is_empty(),
                            egui::Button::new("Применить токен"),
                        )
                        .clicked()
                    {
                        self.apply_manual_token();
                    }
                });
                ui.add(
                    egui::TextEdit::multiline(&mut self.manual_token)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("{\"access_token\":\"...\"}"),
                );
            });
    }

    fn page_local(&mut self, ui: &mut egui::Ui) {
        ui.label("В этой папке будет храниться копия выбранных папок облака.");
        ui.label(
            "Не выбирайте корень файловой системы или весь домашний каталог — \
             лучше отдельная папка, например ~/YandexDisk.",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Папка синхронизации:");
            ui.add(
                egui::TextEdit::singleline(&mut self.local_root)
                    .desired_width(460.0)
                    .hint_text("~/YandexDisk"),
            );
            if ui.button("Обзор…").clicked() {
                if let Some(path) = pick_dir(&self.local_root) {
                    self.local_root = path;
                }
            }
        });
        if !self.local_root.trim().is_empty() && !self.local_root_valid() {
            ui.colored_label(
                egui::Color32::from_rgb(200, 70, 70),
                "Выберите отдельную папку (не / и не весь домашний каталог).",
            );
        }
    }

    fn page_folders(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "Отметьте папки облака, которые нужно синхронизировать. Вложенные папки загружаются по мере раскрытия.",
        );
        ui.label("Нажмите «+» у папки, чтобы загрузить её подпапки (без долгого полного обхода).");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.busy && !self.folders_loading,
                    egui::Button::new("Обновить из облака"),
                )
                .clicked()
            {
                self.start_folders(ui.ctx().clone());
            }
            if self.folders_loaded {
                if ui.button("Выбрать все").clicked() {
                    tree::select_all(&mut self.selected, &self.folder_tree);
                }
                if ui.button("Снять все").clicked() {
                    self.selected.clear();
                }
            }
            ui.separator();
            ui.label(format!(
                "Отмечено: {} · всего папок: {}",
                self.selected.len(),
                self.total_selected_folders()
            ));
        });

        if self.folders_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                if let Some(parent) = &self.folders_loading_parent {
                    ui.label(format!("Загружаю подпапки «{parent}»…"));
                } else {
                    ui.label("Загружаю список папок…");
                }
            });
        }

        if self.folders_loaded {
            ui.horizontal(|ui| {
                ui.label("Фильтр:");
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
            let ctx = ui.ctx().clone();
            let mut expand_request: Option<String> = None;
            egui::ScrollArea::vertical()
                .id_salt("folder-tree")
                .auto_shrink([false, false])
                .max_height(460.0)
                .show(ui, |ui| {
                    if filter.is_empty() {
                        expand_request = tree::show_tree_lazy(
                            ui,
                            &self.folder_tree,
                            0,
                            &mut self.selected,
                            &mut self.expanded,
                            &self.loaded_parents,
                            self.folders_loading_parent.as_deref(),
                        );
                    } else {
                        let matches: Vec<String> = self
                            .folders_list
                            .iter()
                            .filter(|path| path.to_lowercase().contains(&filter))
                            .cloned()
                            .collect();
                        show_flat(ui, &matches, &mut self.selected, 500);
                    }
                });
            if let Some(parent) = expand_request {
                self.start_folders_for(Some(parent), ctx);
            }
        } else {
            ui.add_space(6.0);
            ui.label("Список ещё не загружен. Можно ввести папки вручную через запятую:");
            ui.add(
                egui::TextEdit::singleline(&mut self.folders_text)
                    .desired_width(f32::INFINITY)
                    .hint_text("например: Документы, Фото"),
            );
            let known = self.chosen_folders();
            if !known.is_empty() {
                ui.label(format!("Из настроек: {}", known.join(", ")));
            }
        }
    }

    fn page_options(&mut self, ui: &mut egui::Ui) {
        self.form.local_root = self.local_root.clone();
        self.form.ui(ui);
        self.local_root = self.form.local_root.clone();

        if self.mode == Mode::Configure {
            ui.add_space(12.0);
            let busy = self.busy;
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled_ui(!busy, |ui| {
                        theme::button(
                            ui,
                            "Пересинхронизировать все папки",
                            theme::ButtonKind::Secondary,
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.start_action(ui.ctx().clone(), "resync");
                }
                if ui
                    .add_enabled_ui(!busy, |ui| {
                        theme::button(ui, "Перезапустить службу", theme::ButtonKind::Secondary)
                    })
                    .inner
                    .clicked()
                {
                    self.start_action(ui.ctx().clone(), "restart");
                }
                if ui
                    .add_enabled_ui(!busy, |ui| {
                        theme::button(ui, "Открыть журнал", theme::ButtonKind::Secondary)
                    })
                    .inner
                    .clicked()
                {
                    self.start_action(ui.ctx().clone(), "open-log");
                }
            });
        }
    }

    fn page_summary(&mut self, ui: &mut egui::Ui) {
        let folders = self.chosen_folders();
        ui.heading(match self.mode {
            Mode::Install => "Установка",
            Mode::Update => "Обновление",
            Mode::Configure => "Сохранение настроек",
        });
        egui::Grid::new("summary-grid")
            .num_columns(2)
            .spacing([14.0, 6.0])
            .show(ui, |ui| {
                ui.label("Каталог:");
                ui.label(&self.prefix);
                ui.end_row();
                ui.label("Локальная папка:");
                ui.label(self.local_root.trim());
                ui.end_row();
                ui.label("Папок облака:");
                ui.label(format!(
                    "{} корневых · {} с вложенными",
                    folders.len(),
                    self.total_selected_folders()
                ));
                ui.end_row();
                ui.label("Интервал:");
                ui.label(format!("{} мин", self.form.interval_min));
                ui.end_row();
                ui.label("Конфликты:");
                ui.label(settings_label(&self.form.conflict_resolve));
                ui.end_row();
                ui.label("Автозапуск:");
                ui.label(if self.form.autostart {
                    "включён"
                } else {
                    "выключен"
                });
                ui.end_row();
                if !cfg!(target_os = "macos") {
                    ui.label("Виджет панели:");
                    ui.label(if self.form.panel_widget {
                        "да"
                    } else {
                        "нет"
                    });
                    ui.end_row();
                    ui.label("Меню Dolphin:");
                    ui.label(if self.form.dolphin { "да" } else { "нет" });
                    ui.end_row();
                }
                ui.label("Ярлык на столе:");
                ui.label(if self.form.desktop_shortcut {
                    "да"
                } else {
                    "нет"
                });
                ui.end_row();
            });

        if !folders.is_empty() {
            ui.add_space(6.0);
            ui.label("Папки:");
            egui::ScrollArea::vertical()
                .id_salt("summary-folders")
                .max_height(140.0)
                .show(ui, |ui| {
                    for folder in folders.iter().take(200) {
                        ui.label(format!("• {folder}"));
                    }
                    if folders.len() > 200 {
                        ui.label(format!("… и ещё {}", folders.len() - 200));
                    }
                });
        }

        ui.add_space(6.0);
        if !self.local_root_valid() {
            ui.colored_label(
                egui::Color32::from_rgb(200, 70, 70),
                "Укажите корректную локальную папку на шаге «Локальная папка».",
            );
        }
        if folders.is_empty() {
            ui.colored_label(
                egui::Color32::from_rgb(200, 70, 70),
                "Выберите хотя бы одну папку облака.",
            );
        }
        if self.mode != Mode::Configure
            && self.access_ok != Some(true)
            && self
                .check
                .as_ref()
                .and_then(|check| check.get("access"))
                .and_then(Value::as_bool)
                != Some(true)
        {
            ui.colored_label(
                egui::Color32::from_rgb(200, 70, 70),
                "Доступ к облаку не настроен — вернитесь на шаг «Подключение».",
            );
        }

        if ui
            .add_enabled(
                !self.busy,
                egui::Button::new(match self.mode {
                    Mode::Install => "Установить сейчас",
                    Mode::Update => "Обновить сейчас",
                    Mode::Configure => "Сохранить настройки",
                }),
            )
            .clicked()
        {
            match self.mode {
                Mode::Configure => {
                    if !self.local_root_valid() {
                        self.error = Some("Укажите корректную локальную папку.".into());
                    } else if folders.is_empty() {
                        self.error = Some("Выберите хотя бы одну папку облака.".into());
                    } else {
                        self.start_save_config(ui.ctx().clone());
                    }
                }
                _ => {
                    if self.local_root_valid()
                        && !folders.is_empty()
                        && (self.access_ok == Some(true)
                            || self
                                .check
                                .as_ref()
                                .and_then(|check| check.get("access"))
                                .and_then(Value::as_bool)
                                == Some(true))
                    {
                        self.start_install(ui.ctx().clone());
                    } else {
                        self.error = Some("Проверьте выделенные красным пункты.".into());
                    }
                }
            }
        }

        if self.installed.is_some() && self.mode == Mode::Install {
            ui.add_space(8.0);
            ui.separator();
            ui.label("Удаление программы:");
            ui.checkbox(
                &mut self.purge_data,
                "удалить настройки подключения и локальные копии",
            );
            if ui
                .add_enabled(!self.busy, egui::Button::new("Удалить программу"))
                .clicked()
            {
                let args = self.uninstall_args();
                self.page = Page::Progress;
                self.start_installer_job(JobKind::Uninstall, args, ui.ctx().clone());
            }
        }
    }

    fn page_progress(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(if self.busy {
                "Выполняю… Это может занять несколько минут."
            } else {
                "Завершаю…"
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("progress-log")
            .max_height(420.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &self.log {
                    ui.monospace(line);
                }
            });
    }

    fn page_done(&mut self, ui: &mut egui::Ui) {
        if self.error.is_none() {
            ui.colored_label(
                egui::Color32::from_rgb(60, 170, 90),
                egui::RichText::new("✓ Готово").size(20.0),
            );
        } else {
            ui.colored_label(
                egui::Color32::from_rgb(200, 70, 70),
                egui::RichText::new("✗ Завершено с ошибкой").size(20.0),
            );
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if let Some(error) = &self.error {
            ui.colored_label(egui::Color32::from_rgb(200, 70, 70), error);
        }
        ui.add_space(8.0);
        if self.mode != Mode::Configure && self.error.is_none() {
            if cfg!(target_os = "macos") {
                ui.label("Служба синхронизации запущена через LaunchAgent. Трей в Rust-версии пока не реализован.");
            } else if cfg!(windows) {
                ui.label(
                    "Служба синхронизации запущена. Значок появится в системном трее; \
                     панель управления открывается из меню значка или ярлыка «Яндекс.Диск — панель».",
                );
            } else {
                ui.label("Служба синхронизации запущена. Значок появится в системном лотке и на панели KDE.");
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Открыть журнал").clicked() {
                platform::open_path(&self.log_path());
            }
            if ui.button("Открыть папку синхронизации").clicked() {
                let path = Path::new(&self.local_root);
                if !self.local_root.trim().is_empty() {
                    platform::open_path(path);
                }
            }
        });
        ui.add_space(6.0);
        egui::CollapsingHeader::new("Подробный журнал")
            .default_open(false)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("done-log")
                    .max_height(300.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.log {
                            ui.monospace(line);
                        }
                    });
            });
    }

    fn log_path(&self) -> std::path::PathBuf {
        if Path::new(&self.prefix) == Path::new(&self.home) {
            paths::log_path()
        } else {
            state_file(&self.prefix, "logs/sync.log")
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll(ui.ctx());
        if self.busy && ui.ctx().input(|input| input.viewport().close_requested()) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.message = "Дождитесь завершения операции…".into();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));

        let nav = egui::Panel::bottom("wizard-nav").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let back_enabled = !self.busy
                    && self.page != Page::Welcome
                    && self.page != Page::Progress
                    && self.page != Page::Done;
                if ui
                    .add_enabled(back_enabled, egui::Button::new("← Назад"))
                    .clicked()
                {
                    self.back();
                }

                let label = if self.page == Page::Summary {
                    self.action_label()
                } else if self.page == Page::Done {
                    "Закрыть"
                } else {
                    "Далее →"
                };
                let next_enabled = !self.busy
                    && self.page != Page::Progress
                    && self.page != Page::Done
                    && self.can_next();
                if ui
                    .add_enabled(next_enabled, egui::Button::new(label))
                    .clicked()
                {
                    if self.page == Page::Done {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.next(ui.ctx());
                    }
                }

                ui.separator();
                ui.label(self.step_label());
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(200, 70, 70), error);
                }
            });
            ui.add_space(4.0);
        });

        let _ = nav;

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(page_title(self.page));
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("page-scroll")
                .show(ui, |ui| match self.page {
                    Page::Welcome => self.page_welcome(ui),
                    Page::Check => self.page_check(ui),
                    Page::Connect => self.page_connect(ui),
                    Page::Local => self.page_local(ui),
                    Page::Folders => self.page_folders(ui),
                    Page::Options => self.page_options(ui),
                    Page::Summary => self.page_summary(ui),
                    Page::Progress => self.page_progress(ui),
                    Page::Done => self.page_done(ui),
                });
        });
    }
}

fn settings_label(value: &str) -> String {
    settings::CONFLICT_VALUES
        .iter()
        .find(|(key, _)| *key == value)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| value.to_string())
}

fn pick_dir(start: &str) -> Option<String> {
    if cfg!(windows) {
        // Нативный WinForms-диалог (системного kdialog/zenity в Windows нет).
        return platform::pick_folder("Папка синхронизации", start);
    }
    if cfg!(target_os = "macos") {
        let output = Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose folder with prompt \"Локальная папка синхронизации\")",
            ])
            .output()
            .ok()?;
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(path);
            }
        }
        return None;
    }
    let commands: Vec<(&str, Vec<&str>)> = vec![
        ("kdialog", vec!["--getexistingdirectory"]),
        ("zenity", vec!["--file-selection", "--directory"]),
    ];
    for (program, args) in commands {
        if let Ok(output) = Command::new(program).args(args).output() {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn app_base(prefix: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        paths::config_dir()
    } else if cfg!(target_os = "macos") {
        Path::new(prefix)
            .join("Library")
            .join("Application Support")
            .join("yandex-rclone")
    } else {
        Path::new(prefix).join(".local/share/yandex-rclone")
    }
}

fn config_file(prefix: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        paths::config_path()
    } else if cfg!(target_os = "macos") {
        app_base(prefix).join("config.json")
    } else {
        Path::new(prefix).join(".config/yandex-rclone/config.json")
    }
}

fn bin_file(prefix: &str, name: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        Path::new(prefix).join(format!("{name}.exe"))
    } else if cfg!(target_os = "macos") {
        app_base(prefix).join("bin").join(name)
    } else {
        Path::new(prefix).join(".local/bin").join(name)
    }
}

fn state_file(prefix: &str, relative: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        paths::state_dir().join(relative)
    } else if cfg!(target_os = "macos") {
        app_base(prefix).join("state").join(relative)
    } else {
        Path::new(prefix)
            .join(".local/state/yandex-rclone")
            .join(relative)
    }
}

fn installed_file(prefix: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        paths::share_dir().join("installed.json")
    } else {
        app_base(prefix).join("installed.json")
    }
}

pub(crate) fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for path in [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/noto-sans/NotoSans-Regular.ttf",
        "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ] {
        if let Ok(data) = std::fs::read(path) {
            fonts.font_data.insert(
                "cyrillic".to_string(),
                egui::FontData::from_owned(data).into(),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "cyrillic".to_string());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cyrillic".to_string());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn installer_path() -> String {
    if let Ok(value) = std::env::var("YANDEX_RCLONE_INSTALLER") {
        if !value.is_empty() {
            return value;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let name = if cfg!(windows) {
                "yandex-rclone-installer.exe"
            } else {
                "yandex-rclone-installer"
            };
            let candidate = dir.join(name);
            if candidate.exists() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    "yandex-rclone-installer".to_string()
}

fn payload_path() -> String {
    if let Ok(value) = std::env::var("YANDEX_RCLONE_PAYLOAD") {
        if !value.is_empty() {
            return value;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Windows: payload — каталог установки, где лежат exe и icons.
            if cfg!(windows) {
                return dir.to_string_lossy().into_owned();
            }
            if let Some(payload) = dir.parent() {
                return payload.to_string_lossy().into_owned();
            }
        }
    }
    ".".to_string()
}
