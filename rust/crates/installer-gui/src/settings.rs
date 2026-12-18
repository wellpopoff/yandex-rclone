//! Форма настроек синхронизации (аналог ConfigMain.qml, но в egui).
//!
//! Настройки разбиты по вкладкам, как категории в настройках плазмоида.

use eframe::egui;
use serde_json::{json, Map, Value};

pub const CONFLICT_VALUES: &[(&str, &str)] = &[
    ("newer", "Более новый файл"),
    ("older", "Более старый файл"),
    ("larger", "Файл большего размера"),
    ("smaller", "Файл меньшего размера"),
    ("path1", "Копия в облаке"),
    ("path2", "Локальная копия"),
    ("none", "Не разрешать автоматически"),
];

pub const LOSER_VALUES: &[(&str, &str)] = &[
    ("delete", "Удалить (в корзину Яндекса)"),
    ("num", "Переименовать: файл.conflict1"),
    ("pathname", "Переименовать с суффиксом"),
];

pub const RENAME_STRATEGY_VALUES: &[(&str, &str)] = &[
    ("modtime", "По времени изменения (быстро)"),
    ("hash", "По содержимому, md5 (медленно, читает все файлы)"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Main,
    Conflicts,
    Safety,
    Excludes,
    Notifications,
    Links,
    Integration,
    Advanced,
}

const TABS: &[(SettingsTab, &str)] = &[
    (SettingsTab::Main, "Основное"),
    (SettingsTab::Conflicts, "Конфликты"),
    (SettingsTab::Safety, "Безопасность"),
    (SettingsTab::Excludes, "Исключения"),
    (SettingsTab::Notifications, "Уведомления"),
    (SettingsTab::Links, "Ссылки"),
    (SettingsTab::Integration, "Интеграция"),
    (SettingsTab::Advanced, "Дополнительно"),
];

#[derive(Clone)]
pub struct SettingsForm {
    pub tab: SettingsTab,
    pub interval_min: i64,
    pub transfers: i64,
    pub checkers: i64,
    pub tpslimit: i64,
    pub modify_window: String,
    pub bwlimit: String,
    pub track_renames: bool,
    pub track_renames_strategy: String,
    pub watch: bool,
    pub watch_debounce_ms: i64,
    pub watch_cooldown_seconds: i64,
    pub update_auto_check: bool,
    pub create_empty_dirs: bool,
    pub delete_empty_folders: bool,
    pub local_root: String,
    pub require_mount: String,
    pub conflict_resolve: String,
    pub conflict_loser: String,
    pub conflict_suffix: String,
    pub max_delete: i64,
    pub max_delete_size: String,
    pub max_lock: String,
    pub skip_after_failures: i64,
    pub max_run_minutes: i64,
    pub stall_minutes: i64,
    pub excludes: String,
    pub notify_done: bool,
    pub notify_errors: bool,
    pub notify_conflicts: bool,
    pub links_enabled: bool,
    pub links_copy: bool,
    pub links_notify: bool,
    pub links_upload: bool,
    pub links_remote: String,
    pub remote: String,
    pub remote_root: String,
    pub panel_widget: bool,
    pub dolphin: bool,
    pub desktop_shortcut: bool,
    pub autostart: bool,
}

impl Default for SettingsForm {
    fn default() -> Self {
        Self {
            tab: SettingsTab::Main,
            interval_min: 30,
            transfers: 2,
            checkers: 2,
            tpslimit: 4,
            modify_window: "2s".into(),
            bwlimit: String::new(),
            track_renames: true,
            track_renames_strategy: "modtime".into(),
            watch: true,
            watch_debounce_ms: 3000,
            watch_cooldown_seconds: 120,
            update_auto_check: true,
            create_empty_dirs: true,
            delete_empty_folders: false,
            local_root: String::new(),
            require_mount: String::new(),
            conflict_resolve: "none".into(),
            conflict_loser: "pathname".into(),
            conflict_suffix: "conflict".into(),
            max_delete: 100,
            max_delete_size: "1G".into(),
            max_lock: "2m".into(),
            skip_after_failures: 3,
            max_run_minutes: 15,
            stall_minutes: 5,
            excludes: String::new(),
            notify_done: true,
            notify_errors: true,
            notify_conflicts: true,
            links_enabled: true,
            links_copy: true,
            links_notify: true,
            links_upload: true,
            links_remote: String::new(),
            remote: "yandex".into(),
            remote_root: String::new(),
            panel_widget: true,
            dolphin: true,
            desktop_shortcut: false,
            autostart: true,
        }
    }
}

fn as_i64(value: &Value, key: &str, default: i64) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn as_str(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn as_bool(value: &Value, key: &str, default: bool) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(default)
}

impl SettingsForm {
    pub fn from_value(value: &Value) -> Self {
        let cfg = value.get("config").unwrap_or(value);
        let notify = cfg.get("notify").cloned().unwrap_or(Value::Null);
        let integration = cfg.get("integration").cloned().unwrap_or(Value::Null);
        let links = cfg.get("links").cloned().unwrap_or(Value::Null);
        let integration_autostart = match integration.get("autostart") {
            Some(Value::Bool(flag)) => *flag,
            Some(Value::String(text)) => text != "off",
            _ => true,
        };
        let autostart = value
            .get("serviceEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(integration_autostart);
        let excludes = cfg
            .get("excludes")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        Self {
            tab: SettingsTab::Main,
            interval_min: (as_i64(cfg, "intervalSeconds", 1800) / 60).max(1),
            transfers: as_i64(cfg, "transfers", 2),
            checkers: as_i64(cfg, "checkers", 2),
            tpslimit: as_i64(cfg, "tpslimit", 4),
            modify_window: as_str(cfg, "modifyWindow", "2s"),
            bwlimit: as_str(cfg, "bwlimit", ""),
            track_renames: as_bool(cfg, "trackRenames", true),
            track_renames_strategy: as_str(cfg, "trackRenamesStrategy", "modtime"),
            watch: as_bool(cfg, "watch", true),
            watch_debounce_ms: as_i64(cfg, "watchDebounceMs", 3000),
            watch_cooldown_seconds: as_i64(cfg, "watchCooldownSeconds", 120),
            update_auto_check: as_bool(cfg, "updateAutoCheck", true),
            create_empty_dirs: as_bool(cfg, "createEmptyDirs", true),
            delete_empty_folders: as_bool(cfg, "deleteEmptyFolders", false),
            local_root: as_str(cfg, "localRoot", ""),
            require_mount: as_str(cfg, "requireMount", ""),
            conflict_resolve: as_str(cfg, "conflictResolve", "none"),
            conflict_loser: as_str(cfg, "conflictLoser", "pathname"),
            conflict_suffix: as_str(cfg, "conflictSuffix", "conflict"),
            max_delete: as_i64(cfg, "maxDelete", 100),
            max_delete_size: as_str(cfg, "maxDeleteSize", "1G"),
            max_lock: as_str(cfg, "maxLock", "2m"),
            skip_after_failures: as_i64(cfg, "skipAfterFailures", 3),
            max_run_minutes: as_i64(cfg, "maxRunMinutes", 15),
            stall_minutes: as_i64(cfg, "stallMinutes", 5),
            excludes,
            notify_done: notify.get("done").and_then(Value::as_bool).unwrap_or(true),
            notify_errors: notify
                .get("errors")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            notify_conflicts: notify
                .get("conflicts")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            links_enabled: links
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            links_copy: links
                .get("copyToClipboard")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            links_notify: links.get("notify").and_then(Value::as_bool).unwrap_or(true),
            links_upload: links
                .get("autoUpload")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            links_remote: links
                .get("remote")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            remote: as_str(cfg, "remote", "yandex"),
            remote_root: as_str(cfg, "remoteRoot", ""),
            panel_widget: match integration.get("panelWidget") {
                Some(Value::Bool(flag)) => *flag,
                Some(Value::String(text)) => text != "off",
                _ => true,
            },
            dolphin: match integration.get("dolphin") {
                Some(Value::Bool(flag)) => *flag,
                Some(Value::String(text)) => text != "off",
                _ => true,
            },
            desktop_shortcut: integration
                .get("desktopShortcut")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            autostart,
        }
    }

    pub fn to_config_patch(&self) -> Value {
        let excludes: Vec<String> = self
            .excludes
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect();
        let mut integration = Map::new();
        integration.insert(
            "autostart".into(),
            json!(if self.autostart { "on" } else { "off" }),
        );
        integration.insert(
            "panelWidget".into(),
            json!(if self.panel_widget { "on" } else { "off" }),
        );
        integration.insert(
            "dolphin".into(),
            json!(if self.dolphin { "on" } else { "off" }),
        );
        integration.insert("desktopShortcut".into(), json!(self.desktop_shortcut));
        json!({
            "remote": self.remote.trim(),
            "remoteRoot": self.remote_root.trim(),
            "intervalSeconds": self.interval_min.max(1) * 60,
            "transfers": self.transfers.max(1),
            "checkers": self.checkers.max(1),
            "tpslimit": self.tpslimit.max(0),
            "modifyWindow": self.modify_window.trim(),
            "bwlimit": self.bwlimit.trim(),
            "trackRenames": self.track_renames,
            "trackRenamesStrategy": self.track_renames_strategy,
            "watch": self.watch,
            "watchDebounceMs": self.watch_debounce_ms.clamp(500, 60_000),
            "watchCooldownSeconds": self.watch_cooldown_seconds.clamp(30, 3600),
            "updateAutoCheck": self.update_auto_check,
            "createEmptyDirs": self.create_empty_dirs,
            "deleteEmptyFolders": self.delete_empty_folders,
            "localRoot": self.local_root.trim(),
            "requireMount": self.require_mount.trim(),
            "conflictResolve": self.conflict_resolve,
            "conflictLoser": self.conflict_loser,
            "conflictSuffix": self.conflict_suffix.trim(),
            "maxDelete": self.max_delete.max(0),
            "maxDeleteSize": self.max_delete_size.trim(),
            "maxLock": self.max_lock.trim(),
            "skipAfterFailures": self.skip_after_failures.max(1),
            "maxRunMinutes": self.max_run_minutes.max(1),
            "stallMinutes": self.stall_minutes.max(1),
            "excludes": excludes,
            "notify": {
                "done": self.notify_done,
                "errors": self.notify_errors,
                "conflicts": self.notify_conflicts,
            },
            "links": {
                "enabled": self.links_enabled,
                "copyToClipboard": self.links_copy,
                "notify": self.links_notify,
                "autoUpload": self.links_upload,
                "remote": self.links_remote.trim(),
            },
            "integration": Value::Object(integration),
        })
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in TABS {
                ui.selectable_value(&mut self.tab, *tab, *label);
            }
        });
        ui.separator();
        match self.tab {
            SettingsTab::Main => self.ui_main(ui),
            SettingsTab::Conflicts => self.ui_conflicts(ui),
            SettingsTab::Safety => self.ui_safety(ui),
            SettingsTab::Excludes => self.ui_excludes(ui),
            SettingsTab::Notifications => self.ui_notifications(ui),
            SettingsTab::Links => self.ui_links(ui),
            SettingsTab::Integration => self.ui_integration(ui),
            SettingsTab::Advanced => self.ui_advanced(ui),
        }
    }

    fn ui_main(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("settings-main")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Интервал полной проверки, минут:");
                ui.add(egui::DragValue::new(&mut self.interval_min).range(1..=1440));
                ui.end_row();

                ui.label("Одновременных передач:");
                ui.add(egui::DragValue::new(&mut self.transfers).range(1..=32));
                ui.end_row();

                ui.label("Параллельных проверок:");
                ui.add(egui::DragValue::new(&mut self.checkers).range(1..=64));
                ui.end_row();

                ui.label("Запросов к API в секунду:");
                ui.add(egui::DragValue::new(&mut self.tpslimit).range(0..=50));
                ui.end_row();

                ui.label("Окно сравнения времени:");
                ui.add(egui::TextEdit::singleline(&mut self.modify_window).desired_width(160.0));
                ui.end_row();

                ui.label("Лимит скорости:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.bwlimit)
                        .hint_text("пусто = без лимита, например 10M")
                        .desired_width(220.0),
                );
                ui.end_row();

                ui.label("Локальный каталог:");
                ui.add(egui::TextEdit::singleline(&mut self.local_root).desired_width(300.0));
                ui.end_row();

                ui.label("Точка монтирования:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.require_mount)
                        .hint_text("пусто = не проверять")
                        .desired_width(220.0),
                );
                ui.end_row();
            });

        ui.add_space(6.0);
        ui.checkbox(&mut self.track_renames, "Отслеживать переименования");
        if self.track_renames {
            ui.horizontal(|ui| {
                ui.label("Стратегия переименований:");
                egui::ComboBox::from_id_salt("rename-strategy")
                    .selected_text(label_for(
                        RENAME_STRATEGY_VALUES,
                        &self.track_renames_strategy,
                    ))
                    .show_ui(ui, |ui| {
                        for (value, label) in RENAME_STRATEGY_VALUES {
                            ui.selectable_value(
                                &mut self.track_renames_strategy,
                                (*value).to_string(),
                                *label,
                            );
                        }
                    });
            });
            if self.track_renames_strategy == "hash" {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 120, 60),
                    "hash перечитывает все файлы для md5 на каждом цикле — \
                     на HDD это сильно нагружает диск. Рекомендуется modtime.",
                );
            }
        }
        ui.checkbox(
            &mut self.watch,
            "Наблюдать за файлами (мгновенная синхронизация)",
        );
        if self.watch {
            ui.horizontal(|ui| {
                ui.label("Задержка наблюдения, мс:");
                ui.add(
                    egui::DragValue::new(&mut self.watch_debounce_ms).range(500..=60_000),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Пауза между циклами наблюдения, сек:");
                ui.add(
                    egui::DragValue::new(&mut self.watch_cooldown_seconds).range(30..=3600),
                );
            });
        }
        ui.checkbox(
            &mut self.update_auto_check,
            "Проверять обновления раз в сутки",
        );
        ui.checkbox(&mut self.create_empty_dirs, "Синхронизировать пустые папки");
        ui.checkbox(
            &mut self.delete_empty_folders,
            "Удалять в облаке при очистке локальной папки",
        );
        ui.checkbox(&mut self.autostart, "Запускать службу при входе");
    }

    fn ui_conflicts(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("settings-conflicts")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Побеждает:");
                egui::ComboBox::from_id_salt("conflict-resolve")
                    .selected_text(label_for(CONFLICT_VALUES, &self.conflict_resolve))
                    .show_ui(ui, |ui| {
                        for (value, label) in CONFLICT_VALUES {
                            ui.selectable_value(
                                &mut self.conflict_resolve,
                                (*value).to_string(),
                                *label,
                            );
                        }
                    });
                ui.end_row();

                ui.label("Проигравший:");
                egui::ComboBox::from_id_salt("conflict-loser")
                    .selected_text(label_for(LOSER_VALUES, &self.conflict_loser))
                    .show_ui(ui, |ui| {
                        for (value, label) in LOSER_VALUES {
                            ui.selectable_value(
                                &mut self.conflict_loser,
                                (*value).to_string(),
                                *label,
                            );
                        }
                    });
                ui.end_row();

                ui.label("Суффикс:");
                ui.add(egui::TextEdit::singleline(&mut self.conflict_suffix).desired_width(140.0));
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.label(
            "«Удалить» оставляет одну актуальную версию без дубликатов: \
             проигравший файл уходит в корзину облака.",
        );
    }

    fn ui_safety(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("settings-safety")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Максимум удалений за проход (файлов):")
                    .on_hover_text("0 — без ограничения. Это число файлов, а не проценты.");
                ui.add(egui::DragValue::new(&mut self.max_delete).range(0..=100_000));
                ui.end_row();

                ui.label("Максимум удаляемого объёма:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.max_delete_size)
                        .hint_text("например 1G")
                        .desired_width(140.0),
                );
                ui.end_row();

                ui.label("Возраст блокировки bisync:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.max_lock)
                        .hint_text("например 2m")
                        .desired_width(100.0),
                );
                ui.end_row();

                ui.label("Попыток до исключения файла:");
                ui.add(egui::DragValue::new(&mut self.skip_after_failures).range(1..=100));
                ui.end_row();

                ui.label("Максимальная длительность прохода, минут:");
                ui.add(egui::DragValue::new(&mut self.max_run_minutes).range(1..=1440));
                ui.end_row();

                ui.label("Остановка при отсутствии прогресса, минут:");
                ui.add(egui::DragValue::new(&mut self.stall_minutes).range(1..=120));
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.label(
            "Защита от массовых удалений и зависших проходов. \
             Значения 0 в файле настроек означают «без ограничения» там, где это поддерживается.",
        );
    }

    fn ui_excludes(&mut self, ui: &mut egui::Ui) {
        ui.label("Шаблоны исключений, по одному в строке:");
        ui.add(
            egui::TextEdit::multiline(&mut self.excludes)
                .desired_rows(14)
                .desired_width(f32::INFINITY)
                .code_editor(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Зависимости").clicked() {
                add_lines(
                    &mut self.excludes,
                    &[
                        "**/node_modules/**",
                        "**/.deps/**",
                        "**/.deps-macos/**",
                        "**/.venv*/**",
                        "**/venv/**",
                        "**/__pycache__/**",
                        "**/*.pyc",
                    ],
                );
            }
            if ui.button("Сборка").clicked() {
                add_lines(
                    &mut self.excludes,
                    &["**/dist/**", "**/build/**", "**/_toolchain/**"],
                );
            }
            if ui.button("Временные").clicked() {
                add_lines(
                    &mut self.excludes,
                    &[
                        "~$*",
                        ".~lock.*",
                        "*.tmp",
                        ".goutputstream-*",
                        ".DS_Store",
                        "desktop.ini",
                    ],
                );
            }
        });
    }

    fn ui_notifications(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.notify_done, "Сообщать о завершении синхронизации");
        ui.checkbox(&mut self.notify_errors, "Сообщать об ошибках");
        ui.checkbox(&mut self.notify_conflicts, "Сообщать о конфликтах");
        ui.add_space(6.0);
        ui.label("Уведомления показываются через системный центр уведомлений.");
    }

    fn ui_links(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(
            &mut self.links_enabled,
            "Включить публичные ссылки (контекстное меню, плазмоид)",
        );
        ui.add_enabled_ui(self.links_enabled, |ui| {
            ui.checkbox(&mut self.links_copy, "Копировать ссылку в буфер обмена");
            ui.checkbox(&mut self.links_notify, "Показывать уведомление о ссылке");
            ui.checkbox(
                &mut self.links_upload,
                "Загружать файл в облако перед публикацией",
            );
            ui.horizontal(|ui| {
                ui.label("Remote для ссылок:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.links_remote)
                        .hint_text("пусто = основной remote")
                        .desired_width(200.0),
                );
            });
        });
        ui.add_space(6.0);
        ui.label(
            "Ссылка создаётся через `rclone link`. Файл вне папки синхронизации \
             при необходимости сначала загружается в облако.",
        );
    }

    fn ui_integration(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_os = "macos") {
            ui.label("На macOS виджет панели KDE и меню Dolphin не используются.");
            ui.label("Синхронизация запускается через LaunchAgent; трей в Rust-версии пока не реализован.");
            return;
        }
        ui.checkbox(
            &mut self.panel_widget,
            "Показывать виджет «Яндекс.Диск» в панели KDE",
        );
        ui.checkbox(
            &mut self.dolphin,
            "Добавить пункт «Яндекс.Диск — ссылка» в Dolphin",
        );
        ui.checkbox(&mut self.desktop_shortcut, "Создать ярлык на рабочем столе");
        ui.add_space(6.0);
        ui.label(
            "Эти пункты применяются установщиком. Виджет панели — это сам плазмоид;              пункт Dolphin создаёт публичные ссылки из контекстного меню.",
        );
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("settings-advanced")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("rclone remote:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.remote)
                        .hint_text("yandex")
                        .desired_width(180.0),
                );
                ui.end_row();

                ui.label("Подкаталог в облаке:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.remote_root)
                        .hint_text("пусто = корень remote")
                        .desired_width(220.0),
                );
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.colored_label(
            egui::Color32::from_rgb(200, 150, 60),
            "Меняйте remote и подкаталог только если понимаете, что делаете: \
             это меняет источник синхронизации.",
        );
    }
}

fn add_lines(target: &mut String, lines: &[&str]) {
    let mut existing: Vec<String> = target
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToString::to_string)
        .collect();
    for line in lines {
        if !existing.iter().any(|item| item == line) {
            existing.push((*line).to_string());
        }
    }
    *target = existing.join("\n");
}

fn label_for(values: &[(&str, &str)], current: &str) -> String {
    values
        .iter()
        .find(|(value, _)| *value == current)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| current.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_settings_roundtrip() {
        let input = json!({
            "config": {
                "maxRunMinutes": 20,
                "stallMinutes": 7,
                "remote": "yandex",
                "remoteRoot": "Root",
                "trackRenamesStrategy": "hash",
                "watch": false,
                "watchDebounceMs": 5000,
                "watchCooldownSeconds": 600,
                "updateAutoCheck": false,
                "links": {
                    "enabled": false,
                    "copyToClipboard": false,
                    "notify": true,
                    "autoUpload": false,
                    "remote": "yandex"
                },
                "integration": {
                    "autostart": "off",
                    "panelWidget": "off",
                    "dolphin": "off",
                    "desktopShortcut": true
                }
            }
        });
        let form = SettingsForm::from_value(&input);
        assert_eq!(form.max_run_minutes, 20);
        assert_eq!(form.stall_minutes, 7);
        assert_eq!(form.remote_root, "Root");
        assert_eq!(form.track_renames_strategy, "hash");
        assert!(!form.watch);
        assert_eq!(form.watch_debounce_ms, 5000);
        assert_eq!(form.watch_cooldown_seconds, 600);
        assert!(!form.update_auto_check);
        assert!(!form.links_enabled);
        assert!(!form.links_copy);
        assert!(!form.links_upload);
        assert!(!form.autostart);
        assert!(!form.panel_widget);
        assert!(!form.dolphin);
        assert!(form.desktop_shortcut);

        let patch = form.to_config_patch();
        assert_eq!(patch["maxRunMinutes"], 20);
        assert_eq!(patch["stallMinutes"], 7);
        assert_eq!(patch["trackRenamesStrategy"], "hash");
        assert_eq!(patch["watch"], false);
        assert_eq!(patch["watchDebounceMs"], 5000);
        assert_eq!(patch["watchCooldownSeconds"], 600);
        assert_eq!(patch["updateAutoCheck"], false);
        assert_eq!(patch["links"]["enabled"], false);
        assert_eq!(patch["integration"]["panelWidget"], "off");
        assert_eq!(patch["integration"]["desktopShortcut"], true);
    }
}
