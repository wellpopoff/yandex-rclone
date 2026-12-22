use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

pub const BASE_EXCLUDES: &[&str] = &[
    "~$*",
    ".~lock.*",
    "*.tmp",
    ".goutputstream-*",
    ".DS_Store",
    "desktop.ini",
    "**/node_modules/**",
    "**/.deps/**",
    "**/.deps-macos/**",
    "**/__pycache__/**",
    "**/*.pyc",
    "**/.venv*/**",
    "**/venv/**",
    "**/dist/**",
    "**/build/**",
    "**/_toolchain/**",
    "**/.pnpm-store/**",
    "**/target/**",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub remote: String,
    pub remote_root: String,
    pub local_root: String,
    pub require_mount: String,
    pub folders: Vec<String>,
    pub interval_seconds: i64,
    pub bwlimit: String,
    pub conflict_resolve: String,
    pub conflict_loser: String,
    pub conflict_suffix: String,
    pub max_delete: i64,
    pub max_delete_size: String,
    pub max_lock: String,
    pub transfers: i64,
    pub checkers: i64,
    pub tpslimit: i64,
    pub modify_window: String,
    pub track_renames: bool,
    pub track_renames_strategy: String,
    pub watch: bool,
    pub watch_debounce_ms: i64,
    pub watch_cooldown_seconds: i64,
    pub update_auto_check: bool,
    pub create_empty_dirs: bool,
    pub delete_empty_folders: bool,
    pub skip_after_failures: i64,
    pub max_run_minutes: i64,
    pub stall_minutes: i64,
    pub excludes: Vec<String>,
    pub notify: Value,
    pub links: Value,
    pub integration: Value,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            remote: "yandex".into(),
            remote_root: String::new(),
            local_root: "~/YandexDisk".into(),
            require_mount: String::new(),
            folders: Vec::new(),
            interval_seconds: 1800,
            bwlimit: String::new(),
            conflict_resolve: "none".into(),
            conflict_loser: "pathname".into(),
            conflict_suffix: "conflict".into(),
            max_delete: 100,
            max_delete_size: "1G".into(),
            max_lock: "2m".into(),
            transfers: 2,
            checkers: 2,
            tpslimit: 4,
            modify_window: "2s".into(),
            track_renames: true,
            track_renames_strategy: "modtime".into(),
            watch: true,
            watch_debounce_ms: 3000,
            watch_cooldown_seconds: 120,
            update_auto_check: true,
            create_empty_dirs: true,
            delete_empty_folders: false,
            skip_after_failures: 3,
            max_run_minutes: 15,
            stall_minutes: 5,
            excludes: BASE_EXCLUDES.iter().map(|s| s.to_string()).collect(),
            notify: Value::Null,
            links: Value::Null,
            integration: Value::Null,
        }
    }
}

impl Config {
    /// Читает config.json терпимо: неизвестные ключи и null игнорируются,
    /// а неверный тип одного поля не сбрасывает остальные настройки.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let defaults = serde_json::to_value(Config::default()).unwrap_or(Value::Null);
        let mut sanitized = Map::new();
        if let (Some(obj), Some(defaults)) = (value.as_object(), defaults.as_object()) {
            for (key, value) in obj {
                if value.is_null() {
                    continue;
                }
                let Some(default) = defaults.get(key) else {
                    continue;
                };
                let accepted = if key == "folders" || key == "excludes" {
                    value.as_array().map(|items| {
                        Value::Array(
                            items
                                .iter()
                                .filter(|item| item.is_string())
                                .cloned()
                                .collect(),
                        )
                    })
                } else if default.is_null() {
                    // notify/links/integration — произвольные JSON-значения.
                    Some(value.clone())
                } else {
                    match default {
                        Value::Bool(_) if value.is_boolean() => Some(value.clone()),
                        Value::Number(_) if value.as_i64().is_some() => Some(value.clone()),
                        Value::String(_) if value.is_string() => Some(value.clone()),
                        Value::Array(_) if value.is_array() => Some(value.clone()),
                        Value::Object(_) if value.is_object() => Some(value.clone()),
                        _ => None,
                    }
                };
                if let Some(value) = accepted {
                    sanitized.insert(key.clone(), value);
                }
            }
        }
        let mut cfg: Config = serde_json::from_value(Value::Object(sanitized)).unwrap_or_default();
        cfg.normalize();
        cfg
    }

    pub fn normalize(&mut self) {
        let mut set = BTreeSet::new();
        for folder in &self.folders {
            let folder = folder.trim().trim_matches('/').to_string();
            if folder.is_empty() {
                continue;
            }
            // Имя папки не должно выводить за пределы localRoot (.., absolute
            // path, Windows drive prefix). Иначе config.json мог бы заставить
            // демон синхронизировать чужой каталог.
            if !Path::new(&folder)
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
            {
                continue;
            }
            set.insert(folder);
        }
        let mut folders: Vec<String> = set.into_iter().collect();
        folders.sort_by_key(|f| f.matches('/').count());
        let mut result: Vec<String> = Vec::new();
        for folder in folders {
            if !result
                .iter()
                .any(|parent| folder == *parent || folder.starts_with(&format!("{parent}/")))
            {
                result.push(folder);
            }
        }
        self.folders = result;

        let mut excludes = Vec::new();
        for pattern in &self.excludes {
            let pattern = pattern.trim().to_string();
            if !pattern.is_empty() {
                excludes.push(pattern);
            }
        }
        self.excludes = excludes;

        let strategy = self.track_renames_strategy.trim().to_ascii_lowercase();
        self.track_renames_strategy = if strategy == "hash" {
            "hash".to_string()
        } else {
            "modtime".to_string()
        };

        let resolve = self.conflict_resolve.trim().to_ascii_lowercase();
        self.conflict_resolve = if matches!(
            resolve.as_str(),
            "none" | "newer" | "older" | "path1" | "path2" | "larger" | "smaller"
        ) {
            resolve
        } else {
            "none".to_string()
        };
        let loser = self.conflict_loser.trim().to_ascii_lowercase();
        self.conflict_loser = if matches!(loser.as_str(), "num" | "pathname" | "delete") {
            loser
        } else {
            "pathname".to_string()
        };

        // Диапазоны как в Python-версии: защищают от опечаток и от
        // случайного отключения защит вроде maxDelete или skipAfterFailures.
        self.interval_seconds = self.interval_seconds.clamp(30, 86_400);
        self.max_delete = self.max_delete.clamp(0, 100_000);
        self.transfers = self.transfers.clamp(1, 32);
        self.checkers = self.checkers.clamp(1, 64);
        self.tpslimit = self.tpslimit.clamp(0, 50);
        self.skip_after_failures = self.skip_after_failures.clamp(1, 1000);
        self.max_run_minutes = self.max_run_minutes.clamp(0, 1440);
        self.stall_minutes = self.stall_minutes.clamp(0, 120);
        self.watch_debounce_ms = self.watch_debounce_ms.clamp(500, 60_000);
        self.watch_cooldown_seconds = self.watch_cooldown_seconds.clamp(30, 3600);
    }

    pub fn local_root_path(&self) -> PathBuf {
        expand_tilde(&self.local_root)
    }

    pub fn remote_path(&self, folder: &str) -> String {
        let mut parts: Vec<String> = vec![self.remote.trim_matches('/').to_string()];
        for part in [self.remote_root.as_str(), folder] {
            let part = part.trim_matches('/');
            if !part.is_empty() {
                parts.push(part.to_string());
            }
        }
        if parts.len() == 1 {
            format!("{}:", parts[0])
        } else {
            format!("{}:{}", parts[0], parts[1..].join("/"))
        }
    }

    pub fn folder_pairs(&self) -> Vec<(String, String, PathBuf)> {
        let root = self.local_root_path();
        self.folders
            .iter()
            .map(|folder| (folder.clone(), self.remote_path(folder), root.join(folder)))
            .collect()
    }
}

pub fn expand_tilde(value: &str) -> PathBuf {
    if value == "~" {
        return crate::paths::home();
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return crate::paths::home().join(rest);
    }
    PathBuf::from(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_defaults_and_camel_case() {
        let cfg: Config = serde_json::from_str(
            r#"{"watch": false, "watchDebounceMs": 5000, "trackRenamesStrategy": "HASH"}"#,
        )
        .unwrap();
        assert!(!cfg.watch);
        assert_eq!(cfg.watch_debounce_ms, 5000);
        assert_eq!(cfg.track_renames_strategy, "HASH");
        let mut cfg = cfg;
        cfg.normalize();
        assert_eq!(cfg.track_renames_strategy, "hash");

        let value = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(value["watch"], true);
        assert_eq!(value["watchDebounceMs"], 3000);
        assert_eq!(value["watchCooldownSeconds"], 120);
        assert_eq!(value["updateAutoCheck"], true);
        assert_eq!(value["trackRenamesStrategy"], "modtime");
        assert_eq!(value["transfers"], 2);
        assert_eq!(value["checkers"], 2);
        assert_eq!(value["intervalSeconds"], 1800);
    }

    #[test]
    fn normalize_clamps_strategy_and_debounce() {
        let mut cfg = Config {
            track_renames_strategy: "bogus".into(),
            watch_debounce_ms: 10,
            watch_cooldown_seconds: 5,
            ..Config::default()
        };
        cfg.normalize();
        assert_eq!(cfg.track_renames_strategy, "modtime");
        assert_eq!(cfg.watch_debounce_ms, 500);
        assert_eq!(cfg.watch_cooldown_seconds, 30);

        let mut cfg = Config {
            track_renames_strategy: "hash".into(),
            watch_debounce_ms: 999_999,
            watch_cooldown_seconds: 999_999,
            ..Config::default()
        };
        cfg.normalize();
        assert_eq!(cfg.track_renames_strategy, "hash");
        assert_eq!(cfg.watch_debounce_ms, 60_000);
        assert_eq!(cfg.watch_cooldown_seconds, 3600);
    }

    fn temp_config(name: &str, json: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "yandex-rclone-config-{name}-{}-{unique}.json",
            std::process::id()
        ));
        std::fs::write(&path, json).unwrap();
        path
    }

    #[test]
    fn bad_field_keeps_other_settings() {
        let path = temp_config(
            "bad-field",
            r#"{
                "remote": "custom",
                "folders": ["Docs", 42, "Photos"],
                "intervalSeconds": "oops",
                "transfers": 8,
                "deleteEmptyFolders": true,
                "unknownKey": {"kept": "ignored"}
            }"#,
        );
        let cfg = Config::load(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(cfg.remote, "custom");
        assert_eq!(cfg.folders, vec!["Docs".to_string(), "Photos".to_string()]);
        assert_eq!(cfg.interval_seconds, Config::default().interval_seconds);
        assert_eq!(cfg.transfers, 8);
        assert!(cfg.delete_empty_folders);
    }

    #[test]
    fn normalize_clamps_numeric_and_conflict_fields() {
        let mut cfg = Config {
            interval_seconds: 1,
            max_delete: -5,
            transfers: 0,
            checkers: 1000,
            tpslimit: 999,
            skip_after_failures: 0,
            max_run_minutes: -1,
            stall_minutes: 9999,
            conflict_resolve: "BOGUS".into(),
            conflict_loser: "BOGUS".into(),
            ..Config::default()
        };
        cfg.normalize();
        assert_eq!(cfg.interval_seconds, 30);
        assert_eq!(cfg.max_delete, 0);
        assert_eq!(cfg.transfers, 1);
        assert_eq!(cfg.checkers, 64);
        assert_eq!(cfg.tpslimit, 50);
        assert_eq!(cfg.skip_after_failures, 1);
        assert_eq!(cfg.max_run_minutes, 0);
        assert_eq!(cfg.stall_minutes, 120);
        assert_eq!(cfg.conflict_resolve, "none");
        assert_eq!(cfg.conflict_loser, "pathname");
    }

    #[test]
    fn normalize_drops_folders_escaping_root() {
        let mut cfg = Config {
            folders: vec![
                "../escape".into(),
                "Docs".into(),
                "a/../../outside".into(),
                "a/../b".into(),
                ".".into(),
                "Photos/2026".into(),
            ],
            ..Config::default()
        };
        cfg.normalize();
        assert_eq!(
            cfg.folders,
            vec!["Docs".to_string(), "Photos/2026".to_string()]
        );
    }

    #[test]
    fn invalid_json_falls_back_to_defaults() {
        let path = temp_config("invalid", "{not json");
        let cfg = Config::load(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(cfg.remote, Config::default().remote);
        assert!(cfg.folders.is_empty());
    }
}
