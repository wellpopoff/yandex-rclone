//! Rust-трей (Linux SNI через ksni 0.3). Действия делегируются `control`.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
fn main() {
    if let Err(err) = linux::run() {
        eprintln!("{err:#}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn main() {
    if let Err(err) = windows_tray::run() {
        eprintln!("yandex-rclone-tray: {err}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(err) = macos_tray::run() {
        eprintln!("yandex-rclone-tray: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn main() {
    eprintln!("yandex-rclone-tray: платформа не поддерживается.");
    std::process::exit(1);
}

/// Открывает окно настроек — конфигуратор, установленный рядом с треем.
#[cfg(target_os = "linux")]
fn open_settings() {
    let name = if cfg!(windows) {
        "YandexDiskConfigurator"
    } else {
        "yandex-rclone-installer-gui"
    };
    let exe = yandex_rclone_core::platform::app_path(name);
    if !exe.exists() {
        eprintln!("yandex-rclone-tray: не найден {}", exe.display());
        return;
    }
    #[cfg(windows)]
    {
        // Inno Setup передаёт мастеру эти же аргументы.
        let prefix = yandex_rclone_core::paths::install_dir()
            .to_string_lossy()
            .into_owned();
        let _ = yandex_rclone_core::platform::spawn_detached(
            &exe,
            &["--payload", &prefix, "--prefix", &prefix],
        );
        return;
    }
    #[cfg(not(windows))]
    {
        let _ = yandex_rclone_core::platform::spawn_detached(&exe, &[]);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use anyhow::Result;
    use ksni::blocking::TrayMethods;
    use ksni::menu::*;
    use ksni::MenuItem;
    use serde_json::Value;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use yandex_rclone_core::paths;
    use yandex_rclone_core::status::Status;

    #[derive(Clone)]
    struct TrayState {
        state: String,
        folder: String,
        paused: bool,
        last_error: Option<String>,
        folders_done: Option<u64>,
        folders_total: Option<u64>,
    }

    struct YandexTray {
        data: TrayState,
    }

    impl ksni::Tray for YandexTray {
        fn id(&self) -> String {
            "org.yandex.rclone.tray".to_string()
        }

        fn icon_name(&self) -> String {
            match self.data.state.as_str() {
                "syncing" => "view-refresh",
                "paused" => "media-playback-pause",
                "error" | "offline" => "dialog-error",
                "stopped" => "process-stop",
                _ => "folder-cloud",
            }
            .to_string()
        }

        fn title(&self) -> String {
            let mut text = format!("Яндекс.Диск — {}", state_text(&self.data.state));
            if let (Some(done), Some(total)) = (self.data.folders_done, self.data.folders_total) {
                if total > 0 {
                    text.push_str(&format!(" ({done}/{total})"));
                }
            }
            text
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let mut items: Vec<MenuItem<Self>> = vec![StandardItem {
                label: state_text(&self.data.state).to_string(),
                enabled: false,
                ..Default::default()
            }
            .into()];
            if !self.data.folder.is_empty() {
                items.push(
                    StandardItem {
                        label: format!("Папка: {}", self.data.folder),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            if let Some(error) = &self.data.last_error {
                items.push(
                    StandardItem {
                        label: format!("Ошибка: {error}"),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            let pause_action = if self.data.paused { "resume" } else { "pause" };
            let pause_label = if self.data.paused {
                "Продолжить"
            } else {
                "Пауза"
            };
            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: "Синхронизировать".into(),
                    icon_name: "view-refresh".into(),
                    activate: Box::new(|_| run_control("sync")),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: "Передать изменения".into(),
                    icon_name: "go-next".into(),
                    activate: Box::new(|_| run_control("handoff")),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: pause_label.into(),
                    icon_name: "media-playback-pause".into(),
                    activate: Box::new(move |_| run_control(pause_action)),
                    ..Default::default()
                }
                .into(),
            );
            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: "Открыть папку".into(),
                    icon_name: "folder-open".into(),
                    activate: Box::new(|_| run_control("open-folder")),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: "Журнал".into(),
                    icon_name: "text-x-generic".into(),
                    activate: Box::new(|_| run_control("open-log")),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: "Настройки…".into(),
                    icon_name: "preferences-system".into(),
                    activate: Box::new(|_| super::open_settings()),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: "Перезапустить службу".into(),
                    icon_name: "view-refresh".into(),
                    activate: Box::new(|_| run_control("restart")),
                    ..Default::default()
                }
                .into(),
            );
            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: "Выход".into(),
                    icon_name: "application-exit".into(),
                    activate: Box::new(|_| std::process::exit(0)),
                    ..Default::default()
                }
                .into(),
            );
            items
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            run_control("open-folder");
        }
    }

    pub fn run() -> Result<()> {
        let handle = YandexTray { data: load_state() }.spawn()?;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let next = load_state();
            handle.update(move |tray: &mut YandexTray| {
                tray.data = next;
            });
        }
    }

    fn load_state() -> TrayState {
        let status = Status::load(&paths::status_path());
        let paused = paths::flags_dir().join("pause").exists()
            || status
                .data
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let mut state = status.get_str("state").unwrap_or_else(|| "idle".into());
        if paused {
            state = "paused".into();
        }
        TrayState {
            state,
            folder: status.get_str("folder").unwrap_or_default(),
            paused,
            last_error: status.get_str("lastError"),
            folders_done: status.data.get("foldersDone").and_then(Value::as_u64),
            folders_total: status.data.get("foldersTotal").and_then(Value::as_u64),
        }
    }

    fn state_text(state: &str) -> &'static str {
        match state {
            "syncing" => "Синхронизация",
            "paused" => "Пауза",
            "error" => "Ошибка",
            "offline" => "Нет связи",
            "stopped" => "Остановлено",
            "needs-resync" => "Нужен resync",
            _ => "Ожидание изменений",
        }
    }

    fn control_path() -> String {
        if let Ok(value) = std::env::var("YANDEX_RCLONE_CONTROL") {
            if !value.is_empty() {
                return value;
            }
        }
        let local = paths::home().join(".local/bin/yandex-rclone-control");
        if local.exists() {
            return local.to_string_lossy().into_owned();
        }
        "yandex-rclone-control".to_string()
    }

    fn run_control(action: &str) {
        let _ = Command::new(control_path())
            .arg(action)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

// ---------------------------------------------------------------------------
// Windows: нативный трей через Shell_NotifyIconW (без внешних GUI-крейтов).
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod windows_tray {
    use std::ffi::c_void;
    use std::mem::zeroed;
    use std::path::PathBuf;

    use yandex_rclone_core::paths;
    use yandex_rclone_core::platform;
    use yandex_rclone_core::status::Status;

    type Hwnd = isize;
    type Hicon = isize;
    type Hinstance = isize;
    type Hmenu = isize;

    const WM_NULL: u32 = 0x0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_CONTEXTMENU: u32 = 0x007B;
    const WM_TIMER: u32 = 0x0113;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_APP: u32 = 0x8000;
    const TRAY_CALLBACK: u32 = WM_APP + 1;

    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 0x1;
    const NIF_ICON: u32 = 0x2;
    const NIF_TIP: u32 = 0x4;

    const IMAGE_ICON: u32 = 1;
    const LR_LOADFROMFILE: u32 = 0x10;
    const LR_DEFAULTSIZE: u32 = 0x40;

    const MF_STRING: u32 = 0;
    const MF_GRAYED: u32 = 0x1;
    const MF_SEPARATOR: u32 = 0x800;

    const TPM_RIGHTBUTTON: u32 = 0x2;
    const TPM_NONOTIFY: u32 = 0x80;
    const TPM_RETURNCMD: u32 = 0x100;

    const GWLP_USERDATA: i32 = -21;

    const ID_PANEL: u32 = 1;
    const ID_SYNC: u32 = 2;
    const ID_HANDOFF: u32 = 3;
    const ID_PAUSE: u32 = 4;
    const ID_START: u32 = 5;
    const ID_FOLDERS: u32 = 6;
    const ID_CONFLICTS: u32 = 7;
    const ID_SKIPPED: u32 = 8;
    const ID_UPDATES: u32 = 9;
    const ID_SETTINGS: u32 = 10;
    const ID_FOLDER: u32 = 11;
    const ID_LOG: u32 = 12;
    const ID_WEB: u32 = 13;
    const ID_RESYNC: u32 = 14;
    const ID_RETRY: u32 = 15;
    const ID_RESTART: u32 = 16;
    const ID_EXIT: u32 = 17;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
    }

    type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<WndProc>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: Hicon,
        h_cursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: Hwnd,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: Hicon,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_timeout_or_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: Hicon,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hinstance;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: Hmenu,
            instance: Hinstance,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn PostQuitMessage(code: i32);
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn SetTimer(
            hwnd: Hwnd,
            id: usize,
            timeout: u32,
            proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>,
        ) -> usize;
        fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
        fn LoadImageW(
            instance: Hinstance,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            load: u32,
        ) -> Hicon;
        fn LoadIconW(instance: Hinstance, name: *const u16) -> Hicon;
        fn DestroyIcon(icon: Hicon) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn CreatePopupMenu() -> Hmenu;
        fn AppendMenuW(menu: Hmenu, flags: u32, id: usize, item: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: Hmenu,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: Hwnd,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(menu: Hmenu) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *const NotifyIconDataW) -> i32;
    }

    struct TrayState {
        hwnd: Hwnd,
        state: String,
        icon_state: String,
        icon: Hicon,
        folder: String,
        error: Option<String>,
        paused: bool,
        percent: Option<f64>,
        folders_done: Option<u64>,
        folders_total: Option<u64>,
        last_ok: Option<String>,
        conflicts: usize,
        skipped: usize,
        update_latest: Option<String>,
    }

    fn open_panel(tab: Option<&str>) {
        let exe = platform::app_path("YandexDiskConfigurator");
        let exe = if exe.exists() {
            exe
        } else {
            paths::install_dir().join("YandexDiskConfigurator.exe")
        };
        let args: Vec<&str> = match tab {
            Some(value) => vec!["--panel", "--tab", value],
            None => vec!["--panel"],
        };
        if !platform::spawn_detached(&exe, &args) {
            platform::message(
                "Яндекс.Диск",
                "Не удалось открыть панель управления (YandexDiskConfigurator.exe).",
            );
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn copy_wide(destination: &mut [u16], text: &str) {
        if destination.is_empty() {
            return;
        }
        let encoded: Vec<u16> = text.encode_utf16().collect();
        let len = encoded.len().min(destination.len() - 1);
        destination[..len].copy_from_slice(&encoded[..len]);
        destination[len] = 0;
    }

    fn state_text(state: &str) -> &'static str {
        match state {
            "syncing" => "Синхронизация",
            "paused" => "Пауза",
            "error" => "Ошибка",
            "offline" => "Нет связи",
            "stopped" => "Остановлено",
            "needs-resync" => "Нужен resync",
            _ => "Ожидание изменений",
        }
    }

    fn icon_file(state: &str) -> &'static str {
        match state {
            "syncing" => "yd-sync.ico",
            "paused" => "yd-paused.ico",
            "error" | "offline" => "yd-error.ico",
            _ => "yd-idle.ico",
        }
    }

    fn icon_candidates(name: &str) -> Vec<PathBuf> {
        let mut list = Vec::new();
        list.push(paths::install_dir().join("icons").join(name));
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|p| p.to_path_buf()))
        {
            list.push(dir.join("icons").join(name));
            list.push(dir.join(name));
        }
        list.push(paths::share_dir().join("icons").join(name));
        list
    }

    fn load_icon(name: &str) -> Hicon {
        for path in icon_candidates(name) {
            if !path.exists() {
                continue;
            }
            let text = wide(&path.to_string_lossy());
            let icon = unsafe {
                LoadImageW(
                    0,
                    text.as_ptr(),
                    IMAGE_ICON,
                    16,
                    16,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                )
            };
            if icon != 0 {
                return icon;
            }
        }
        unsafe { LoadIconW(0, 32512 as *const u16) }
    }

    fn base_nid(hwnd: Hwnd, icon: Hicon, tooltip: &str) -> NotifyIconDataW {
        let mut nid: NotifyIconDataW = unsafe { zeroed() };
        nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = hwnd;
        nid.u_id = 1;
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = TRAY_CALLBACK;
        nid.h_icon = icon;
        copy_wide(&mut nid.sz_tip, tooltip);
        nid
    }

    fn read_state() -> TrayState {
        let status = Status::load(&paths::status_path());
        let paused = paths::flags_dir().join("pause").exists()
            || status
                .data
                .get("paused")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
        let mut state = status.get_str("state").unwrap_or_else(|| {
            if status.data.is_empty() {
                "stopped".to_string()
            } else {
                "idle".to_string()
            }
        });
        if paused {
            state = "paused".to_string();
        }
        let percent = status.data.get("percent").and_then(|value| value.as_f64());
        let folders_done = status
            .data
            .get("foldersDone")
            .and_then(|value| value.as_u64());
        let folders_total = status
            .data
            .get("foldersTotal")
            .and_then(|value| value.as_u64());
        let conflicts = status
            .data
            .get("conflictCount")
            .and_then(|value| value.as_u64())
            .map(|value| value as usize)
            .or_else(|| {
                status
                    .data
                    .get("conflicts")
                    .and_then(|value| value.as_array())
                    .map(|items| items.len())
            })
            .unwrap_or(0);
        let skipped = status
            .data
            .get("skipped")
            .and_then(|value| value.as_array())
            .map(|items| items.len())
            .unwrap_or(0);
        let update_latest = std::fs::read_to_string(paths::update_state())
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| {
                let available = value
                    .get("available")
                    .and_then(|item| item.as_bool())
                    .unwrap_or(false);
                let latest = value
                    .get("latest")
                    .and_then(|item| item.as_str())
                    .unwrap_or("")
                    .to_string();
                if available && !latest.is_empty() {
                    Some(latest)
                } else {
                    None
                }
            });
        TrayState {
            hwnd: 0,
            state,
            icon_state: String::new(),
            icon: 0,
            folder: status.get_str("folder").unwrap_or_default(),
            error: status.get_str("lastError"),
            paused,
            percent,
            folders_done,
            folders_total,
            last_ok: status.get_str("lastOk"),
            conflicts,
            skipped,
            update_latest,
        }
    }

    fn tooltip(state: &TrayState) -> String {
        let mut text = format!("Яндекс.Диск — {}", state_text(&state.state));
        if state.state == "syncing" {
            if let Some(percent) = state.percent {
                text.push_str(&format!(" · {percent:.0}%"));
            }
            if let (Some(done), Some(total)) = (state.folders_done, state.folders_total) {
                text.push_str(&format!(" ({done}/{total})"));
            }
            if !state.folder.is_empty() {
                let folder: String = state.folder.chars().take(40).collect();
                text.push_str(&format!(" · {folder}"));
            }
        } else if state.state == "error" || state.state == "offline" {
            if let Some(error) = &state.error {
                let short: String = error.chars().take(70).collect();
                text.push_str(&format!(" · {short}"));
            }
        }
        text
    }

    fn refresh(state: &mut TrayState) {
        let next = read_state();
        state.state = next.state;
        state.folder = next.folder;
        state.error = next.error;
        state.paused = next.paused;
        state.percent = next.percent;
        state.folders_done = next.folders_done;
        state.folders_total = next.folders_total;
        state.last_ok = next.last_ok;
        state.conflicts = next.conflicts;
        state.skipped = next.skipped;
        state.update_latest = next.update_latest;
        if state.icon_state != state.state {
            if state.icon != 0 {
                unsafe {
                    DestroyIcon(state.icon);
                }
            }
            state.icon = load_icon(icon_file(&state.state));
            state.icon_state = state.state.clone();
        }
        let tip = tooltip(state);
        let nid = base_nid(state.hwnd, state.icon, &tip);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn run_control(action: &str) {
        let control = platform::app_path("yandex-rclone-control");
        let _ = platform::spawn_detached(&control, &[action]);
    }

    unsafe fn append(menu: Hmenu, flags: u32, id: usize, text: &str) {
        let text = wide(text);
        AppendMenuW(menu, flags, id, text.as_ptr());
    }

    unsafe fn show_menu(state: &mut TrayState) -> u32 {
        let menu = CreatePopupMenu();
        let mut header = format!("Яндекс.Диск — {}", state_text(&state.state));
        if state.state == "syncing" {
            if let Some(percent) = state.percent {
                header.push_str(&format!(" · {percent:.0}%"));
            }
            if let (Some(done), Some(total)) = (state.folders_done, state.folders_total) {
                header.push_str(&format!(" ({done}/{total})"));
            }
        }
        append(menu, MF_STRING | MF_GRAYED, 0, &header);
        if !state.folder.is_empty() {
            let text = format!("Папка: {}", state.folder);
            append(menu, MF_STRING | MF_GRAYED, 0, &text);
        }
        if let Some(error) = &state.error {
            let short: String = error.chars().take(80).collect();
            let text = format!("Ошибка: {short}");
            append(menu, MF_STRING | MF_GRAYED, 0, &text);
        }
        if let Some(last_ok) = &state.last_ok {
            let when: String = last_ok.replace('T', " ").chars().take(16).collect();
            let text = format!("Последняя: {when}");
            append(menu, MF_STRING | MF_GRAYED, 0, &text);
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append(menu, MF_STRING, ID_PANEL as usize, "Открыть панель");
        append(menu, MF_STRING, ID_SYNC as usize, "Синхронизировать сейчас");
        append(menu, MF_STRING, ID_HANDOFF as usize, "Завершить и передать");
        append(
            menu,
            MF_STRING,
            ID_PAUSE as usize,
            if state.paused {
                "Продолжить"
            } else {
                "Пауза"
            },
        );
        if state.state == "stopped" {
            append(menu, MF_STRING, ID_START as usize, "Запустить службу");
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append(menu, MF_STRING, ID_FOLDERS as usize, "Папки синхронизации…");
        let conflicts_label = if state.conflicts > 0 {
            format!("Конфликты: {}…", state.conflicts)
        } else {
            "Конфликты: нет".to_string()
        };
        append(menu, MF_STRING, ID_CONFLICTS as usize, &conflicts_label);
        let skipped_label = if state.skipped > 0 {
            format!("Пропущенные файлы: {}…", state.skipped)
        } else {
            "Пропущенные файлы: нет".to_string()
        };
        append(menu, MF_STRING, ID_SKIPPED as usize, &skipped_label);
        let updates_label = match &state.update_latest {
            Some(latest) => format!("Доступно обновление {latest}…"),
            None => "Обновления…".to_string(),
        };
        append(menu, MF_STRING, ID_UPDATES as usize, &updates_label);
        append(menu, MF_STRING, ID_SETTINGS as usize, "Настройки…");
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append(menu, MF_STRING, ID_FOLDER as usize, "Открыть папку");
        append(menu, MF_STRING, ID_LOG as usize, "Журнал");
        append(menu, MF_STRING, ID_WEB as usize, "Яндекс.Диск в браузере");
        append(
            menu,
            MF_STRING,
            ID_RESYNC as usize,
            "Пересинхронизировать все папки",
        );
        append(menu, MF_STRING, ID_RETRY as usize, "Повторить пропущенные");
        append(menu, MF_STRING, ID_RESTART as usize, "Перезапустить службу");
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append(menu, MF_STRING, ID_EXIT as usize, "Выход");

        let mut point = Point { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(state.hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            point.x,
            point.y,
            0,
            state.hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(state.hwnd, WM_NULL, 0, 0);
        command as u32
    }

    unsafe fn handle_menu(state: &mut TrayState, command: u32) {
        match command {
            ID_PANEL => open_panel(None),
            ID_SYNC => run_control("sync"),
            ID_HANDOFF => run_control("handoff"),
            ID_PAUSE => run_control(if state.paused { "resume" } else { "pause" }),
            ID_START => run_control("start"),
            ID_FOLDERS => open_panel(Some("folders")),
            ID_CONFLICTS => open_panel(Some("conflicts")),
            ID_SKIPPED => open_panel(Some("skipped")),
            ID_UPDATES => open_panel(Some("updates")),
            ID_SETTINGS => open_panel(Some("settings")),
            ID_FOLDER => run_control("open-folder"),
            ID_LOG => run_control("open-log"),
            ID_WEB => run_control("open-web"),
            ID_RESYNC => run_control("resync"),
            ID_RETRY => run_control("retry-skipped"),
            ID_RESTART => run_control("restart"),
            ID_EXIT => {
                DestroyWindow(state.hwnd);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn wndproc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
        match msg {
            WM_TIMER => {
                if !pointer.is_null() {
                    refresh(&mut *pointer);
                }
                0
            }
            TRAY_CALLBACK => {
                if !pointer.is_null() {
                    let event = lparam as u32;
                    if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                        let state = &mut *pointer;
                        let command = show_menu(state);
                        handle_menu(state, command);
                    } else if event == WM_LBUTTONUP {
                        open_panel(None);
                    }
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                if !pointer.is_null() {
                    let state = &mut *pointer;
                    let nid = base_nid(hwnd, state.icon, "");
                    Shell_NotifyIconW(NIM_DELETE, &nid);
                    if state.icon != 0 {
                        DestroyIcon(state.icon);
                    }
                    drop(Box::from_raw(pointer));
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn run() -> Result<(), String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("YandexRcloneTrayWindow");
            let class = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(wndproc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: 0,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return Err("не удалось зарегистрировать окно трея".into());
            }
            let title = wide("Яндекс.Диск");
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                instance,
                std::ptr::null_mut(),
            );
            if hwnd == 0 {
                return Err("не удалось создать окно трея".into());
            }

            let mut state = Box::new(read_state());
            state.hwnd = hwnd;
            state.icon = load_icon(icon_file(&state.state));
            state.icon_state = state.state.clone();
            let startup_tip = tooltip(&state);
            let nid = base_nid(hwnd, state.icon, &startup_tip);
            Shell_NotifyIconW(NIM_ADD, &nid);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            SetTimer(hwnd, 1, 2000, None);

            let mut msg: Msg = zeroed();
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            KillTimer(hwnd, 1);
            DestroyWindow(hwnd);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// macOS: menu-bar трей через tray-icon + winit.
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod macos_tray {
    use std::path::PathBuf;
    use std::time::Duration;

    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
    use winit::window::WindowId;

    use yandex_rclone_core::paths;
    use yandex_rclone_core::platform;
    use yandex_rclone_core::status::Status;

    enum UserEvent {
        Refresh,
        Menu(String),
    }

    #[derive(Clone, PartialEq, Eq)]
    struct TrayState {
        state: String,
        folder: String,
        error: Option<String>,
        paused: bool,
    }

    struct App {
        proxy: EventLoopProxy<UserEvent>,
        tray: Option<TrayIcon>,
        menu: Option<MenuHandles>,
        state: TrayState,
        icon_state: String,
        started: bool,
    }

    fn read_state() -> TrayState {
        let status = Status::load(&paths::status_path());
        let paused = paths::flags_dir().join("pause").exists()
            || status
                .data
                .get("paused")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
        let mut state = status.get_str("state").unwrap_or_else(|| {
            if status.data.is_empty() {
                "stopped".to_string()
            } else {
                "idle".to_string()
            }
        });
        if paused {
            state = "paused".to_string();
        }
        TrayState {
            state,
            folder: status.get_str("folder").unwrap_or_default(),
            error: status.get_str("lastError"),
            paused,
        }
    }

    fn state_text(state: &str) -> &'static str {
        match state {
            "syncing" => "Синхронизация",
            "paused" => "Пауза",
            "error" => "Ошибка",
            "offline" => "Нет связи",
            "stopped" => "Остановлено",
            "needs-resync" => "Нужен resync",
            _ => "Ожидание изменений",
        }
    }

    fn icon_file(state: &str) -> &'static str {
        match state {
            "syncing" => "yd-sync.png",
            "paused" => "yd-paused.png",
            "error" | "offline" => "yd-error.png",
            _ => "yd-idle.png",
        }
    }

    fn icon_candidates(name: &str) -> Vec<PathBuf> {
        let mut list = vec![paths::share_dir().join("icons").join(name)];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(bin) = exe.parent() {
                list.push(bin.join(name));
                if let Some(payload) = bin.parent() {
                    list.push(payload.join("share/icons").join(name));
                }
            }
        }
        list
    }

    fn load_icon(state: &str) -> Option<Icon> {
        for path in icon_candidates(icon_file(state)) {
            if !path.exists() {
                continue;
            }
            let Ok(image) = image::open(&path) else {
                continue;
            };
            let rgba = image.to_rgba8();
            let (width, height) = (rgba.width(), rgba.height());
            if let Ok(icon) = Icon::from_rgba(rgba.into_raw(), width, height) {
                return Some(icon);
            }
        }
        None
    }

    fn tooltip(state: &TrayState) -> String {
        format!("Яндекс.Диск — {}", state_text(&state.state))
    }

    /// Дешёвый признак изменения состояния: mtime/размер status.json и наличие
    /// флага паузы. Нужен, чтобы не будить event loop winit каждые 2 секунды,
    /// пока меню открыто.
    fn state_signature() -> (Option<std::time::SystemTime>, u64, bool) {
        let meta = std::fs::metadata(paths::status_path()).ok();
        let modified = meta.as_ref().and_then(|value| value.modified().ok());
        let len = meta.map(|value| value.len()).unwrap_or(0);
        let paused = paths::flags_dir().join("pause").exists();
        (modified, len, paused)
    }

    struct MenuHandles {
        status: MenuItem,
        folder: MenuItem,
        error: MenuItem,
        pause: MenuItem,
    }

    fn folder_text(state: &TrayState) -> String {
        if state.folder.is_empty() {
            "Папка: не выбрана".to_string()
        } else {
            format!("Папка: {}", state.folder)
        }
    }

    fn error_text(state: &TrayState) -> String {
        const MAX_CHARS: usize = 120;
        match &state.error {
            Some(error) => {
                let short: String = error.chars().take(MAX_CHARS).collect();
                if error.chars().count() > MAX_CHARS {
                    format!("Ошибка: {short}…")
                } else {
                    format!("Ошибка: {short}")
                }
            }
            None => "Ошибок нет".to_string(),
        }
    }

    fn pause_text(state: &TrayState) -> &'static str {
        if state.paused {
            "Продолжить"
        } else {
            "Пауза"
        }
    }

    fn build_menu(state: &TrayState) -> (Menu, MenuHandles) {
        let menu = Menu::new();
        let status = MenuItem::with_id("status", state_text(&state.state), false, None);
        let folder = MenuItem::with_id("folder-info", folder_text(state), false, None);
        let error = MenuItem::with_id("error-info", error_text(state), false, None);
        let pause = MenuItem::with_id("pause", pause_text(state), true, None);
        let _ = menu.append(&status);
        let _ = menu.append(&folder);
        let _ = menu.append(&error);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&MenuItem::with_id("sync", "Синхронизировать", true, None));
        let _ = menu.append(&MenuItem::with_id(
            "handoff",
            "Передать изменения",
            true,
            None,
        ));
        let _ = menu.append(&pause);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&MenuItem::with_id(
            "open-folder",
            "Открыть папку",
            true,
            None,
        ));
        let _ = menu.append(&MenuItem::with_id("log", "Журнал", true, None));
        let _ = menu.append(&MenuItem::with_id("settings", "Настройки…", true, None));
        let _ = menu.append(&MenuItem::with_id(
            "restart",
            "Перезапустить службу",
            true,
            None,
        ));
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&MenuItem::with_id("quit", "Выход", true, None));
        (
            menu,
            MenuHandles {
                status,
                folder,
                error,
                pause,
            },
        )
    }

    fn run_control(action: &str) {
        let control = platform::app_path("yandex-rclone-control");
        let _ = platform::spawn_detached(&control, &[action]);
    }

    fn open_settings_panel() {
        let exe = platform::app_path("yandex-rclone-installer-gui");
        if !exe.exists() {
            eprintln!("yandex-rclone-tray: не найден {}", exe.display());
            return;
        }
        // Как в Windows-трее: открываем панель управления сразу на вкладке
        // настроек, а не мастер установки/первичной настройки.
        let _ = platform::spawn_detached(&exe, &["--panel", "--tab", "settings"]);
    }

    impl App {
        fn refresh(&mut self) {
            let next = read_state();
            // Пока состояние не изменилось, не трогаем NSStatusItem: на macOS
            // замена меню во время его открытия ломает/закрывает меню.
            if next == self.state {
                return;
            }
            let state_changed = next.state != self.state.state;
            self.state = next;
            let Some(tray) = &self.tray else {
                return;
            };
            // Обновляем пункты существующего меню на месте, а не заменяем
            // NSMenu: иначе открытое меню закрывается при смене статуса.
            if let Some(menu) = &self.menu {
                menu.status.set_text(state_text(&self.state.state));
                menu.folder.set_text(folder_text(&self.state));
                menu.error.set_text(error_text(&self.state));
                menu.pause.set_text(pause_text(&self.state));
            }
            if state_changed {
                let _ = tray.set_tooltip(Some(tooltip(&self.state)));
                if self.icon_state != self.state.state {
                    if let Some(icon) = load_icon(&self.state.state) {
                        let _ = tray.set_icon(Some(icon));
                    }
                    self.icon_state = self.state.state.clone();
                }
            }
        }

        fn handle(&mut self, event_loop: &ActiveEventLoop, id: &str) {
            match id {
                "sync" => run_control("sync"),
                "handoff" => run_control("handoff"),
                "pause" => run_control(if self.state.paused { "resume" } else { "pause" }),
                "open-folder" => run_control("open-folder"),
                "log" => run_control("open-log"),
                "settings" => open_settings_panel(),
                "restart" => run_control("restart"),
                "quit" => {
                    // «Выход» закрывает всё приложение, а не только иконку:
                    // синхронно выгружаем LaunchAgent синхронизации и завершаем
                    // панель/control/утилиты. Трей выходит штатно (код 0),
                    // поэтому его LaunchAgent не перезапускает иконку;
                    // при следующем входе оба агента снова стартуют.
                    let script = concat!(
                        "launchctl bootout gui/$(id -u)/com.yandex.rclone >/dev/null 2>&1 || true; ",
                        "for n in yandex-rclone-installer-gui yandex-rclone-installer ",
                        "yandex-rclone-control yandex-rclone-sync yandex-rclone-link ",
                        "yandex-rclone-menu yandex-rclone-setup-oauth yandex-rclone-setup-webdav; do ",
                        "pkill -TERM -x \"$n\" >/dev/null 2>&1 || true; done"
                    );
                    let _ = std::process::Command::new("/bin/sh")
                        .args(["-c", script])
                        .status();
                    event_loop.exit();
                    return;
                }
                _ => return,
            }
            self.refresh();
        }
    }

    impl ApplicationHandler<UserEvent> for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.started {
                return;
            }
            self.started = true;
            self.state = read_state();
            let (menu, handles) = build_menu(&self.state);
            let mut builder = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip(tooltip(&self.state))
                .with_menu_on_left_click(true);
            if let Some(icon) = load_icon(&self.state.state) {
                builder = builder.with_icon(icon);
            }
            match builder.build() {
                Ok(tray) => {
                    self.tray = Some(tray);
                    self.menu = Some(handles);
                    self.icon_state = self.state.state.clone();
                }
                Err(err) => {
                    eprintln!("yandex-rclone-tray: {err}");
                    event_loop.exit();
                    return;
                }
            }
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let mut last = state_signature();
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    let signature = state_signature();
                    if signature == last {
                        continue;
                    }
                    last = signature;
                    if proxy.send_event(UserEvent::Refresh).is_err() {
                        break;
                    }
                }
            });
        }

        fn window_event(
            &mut self,
            _event_loop: &ActiveEventLoop,
            _window_id: WindowId,
            _event: WindowEvent,
        ) {
        }

        fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
            match event {
                UserEvent::Refresh => self.refresh(),
                UserEvent::Menu(id) => self.handle(event_loop, &id),
            }
        }
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        let mut builder = EventLoop::<UserEvent>::with_user_event();
        builder.with_activation_policy(ActivationPolicy::Accessory);
        let event_loop = builder.build()?;
        let proxy = event_loop.create_proxy();
        let handler_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = handler_proxy.send_event(UserEvent::Menu(event.id.0.clone()));
        })));
        let mut app = App {
            proxy,
            tray: None,
            menu: None,
            state: read_state(),
            icon_state: String::new(),
            started: false,
        };
        event_loop.run_app(&mut app)?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn state(state: &str, folder: &str, error: Option<&str>, paused: bool) -> TrayState {
            TrayState {
                state: state.to_string(),
                folder: folder.to_string(),
                error: error.map(ToString::to_string),
                paused,
            }
        }

        #[test]
        fn menu_texts_cover_empty_and_long_values() {
            let idle = state("idle", "", None, false);
            assert_eq!(folder_text(&idle), "Папка: не выбрана");
            assert_eq!(error_text(&idle), "Ошибок нет");
            assert_eq!(pause_text(&idle), "Пауза");

            let paused = state("paused", "Docs", None, true);
            assert_eq!(folder_text(&paused), "Папка: Docs");
            assert_eq!(pause_text(&paused), "Продолжить");

            let long = "x".repeat(200);
            let failed = state("error", "Docs", Some(long.as_str()), false);
            let text = error_text(&failed);
            assert!(text.ends_with('…'));
            assert!(text.chars().count() < 140);
        }
    }
}
