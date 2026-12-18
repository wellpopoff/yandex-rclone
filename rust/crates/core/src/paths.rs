use std::path::PathBuf;

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

pub fn home() -> PathBuf {
    env_path("HOME")
        .or_else(|| env_path("USERPROFILE"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Каталог настроек. На macOS — `~/Library/Application Support/yandex-rclone`
/// (как в Python-версии), на Linux — XDG.
pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        let base = env_path("APPDATA").unwrap_or_else(|| home().join("AppData/Roaming"));
        return base.join("yandex-rclone");
    }
    if cfg!(target_os = "macos") {
        return home()
            .join("Library")
            .join("Application Support")
            .join("yandex-rclone");
    }
    env_path("XDG_CONFIG_HOME")
        .unwrap_or_else(|| home().join(".config"))
        .join("yandex-rclone")
}

/// Каталог состояния. На macOS — `.../yandex-rclone/state`, на Linux — XDG.
pub fn state_dir() -> PathBuf {
    if cfg!(windows) {
        let base = env_path("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData/Local"));
        return base.join("yandex-rclone");
    }
    if cfg!(target_os = "macos") {
        return config_dir().join("state");
    }
    env_path("XDG_STATE_HOME")
        .unwrap_or_else(|| home().join(".local/state"))
        .join("yandex-rclone")
}

/// Каталог данных программы (иконки, бэкапы, installed.json).
pub fn share_dir() -> PathBuf {
    if cfg!(windows) {
        return config_dir();
    }
    if cfg!(target_os = "macos") {
        return config_dir();
    }
    env_path("XDG_DATA_HOME")
        .unwrap_or_else(|| home().join(".local/share"))
        .join("yandex-rclone")
}

/// Каталог исполняемых файлов.
pub fn bin_dir() -> PathBuf {
    if cfg!(windows) || cfg!(target_os = "macos") {
        return share_dir().join("bin");
    }
    home().join(".local/bin")
}

pub fn installed_path() -> PathBuf {
    share_dir().join("installed.json")
}

/// LaunchAgent синхронизации (используется только на macOS).
pub fn launch_agent_path() -> PathBuf {
    home()
        .join("Library")
        .join("LaunchAgents")
        .join("com.yandex.rclone.plist")
}

/// LaunchAgent трея (используется только на macOS).
pub fn launch_agent_tray_path() -> PathBuf {
    home()
        .join("Library")
        .join("LaunchAgents")
        .join("com.yandex.rclone.tray.plist")
}

/// Каталог установки приложения (Windows).
///
/// `%LOCALAPPDATA%\Programs\yandex-rclone` — как у Python-установщика.
/// На Linux/macOS бинари ставятся в `bin_dir`, эта функция не используется.
pub fn install_dir() -> PathBuf {
    if cfg!(windows) {
        let base = env_path("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData/Local"));
        return base.join("Programs").join("yandex-rclone");
    }
    bin_dir()
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn rclone_config() -> PathBuf {
    if cfg!(windows) {
        let base = env_path("APPDATA").unwrap_or_else(|| home().join("AppData/Roaming"));
        return base.join("rclone/rclone.conf");
    }
    env_path("RCLONE_CONFIG").unwrap_or_else(|| home().join(".config/rclone/rclone.conf"))
}

pub fn status_path() -> PathBuf {
    state_dir().join("status.json")
}

pub fn log_path() -> PathBuf {
    state_dir().join("logs/sync.log")
}

pub fn flags_dir() -> PathBuf {
    state_dir().join("flags")
}

pub fn bisync_dir() -> PathBuf {
    state_dir().join("bisync")
}

pub fn first_run_dir() -> PathBuf {
    state_dir().join("first-run")
}

pub fn skip_path() -> PathBuf {
    state_dir().join("skip.json")
}

/// История конфликтов синхронизации (не сбрасывается каждый цикл).
pub fn conflicts_path() -> PathBuf {
    state_dir().join("conflicts.json")
}

pub fn cloud_cache() -> PathBuf {
    state_dir().join("cloud-folders.json")
}

pub fn lock_path() -> PathBuf {
    state_dir().join(".lock")
}

/// Состояние проверки/установки обновлений.
pub fn update_state() -> PathBuf {
    state_dir().join("update.json")
}

pub fn update_lock() -> PathBuf {
    state_dir().join(".update.lock")
}

/// Каталог для скачанных установщиков обновлений.
pub fn update_cache_dir() -> PathBuf {
    if cfg!(windows) {
        return state_dir().join("updates");
    }
    if cfg!(target_os = "macos") {
        return home().join("Library/Caches/yandex-rclone/updates");
    }
    env_path("XDG_CACHE_HOME")
        .unwrap_or_else(|| home().join(".cache"))
        .join("yandex-rclone")
        .join("updates")
}
