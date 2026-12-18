//! Форма настроек синхронизации (аналог ConfigMain.qml, но в egui).
//!
//! Настройки разбиты по категориям, как в настройках плазмоида.
//! Оформление — карточки и современные контролы из `crate::theme`.

use eframe::egui;
use serde_json::{json, Map, Value};

use crate::theme;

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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

impl SettingsTab {
    pub const ALL: [SettingsTab; 8] = [
        SettingsTab::Main,
        SettingsTab::Conflicts,
        SettingsTab::Safety,
        SettingsTab::Excludes,
        SettingsTab::Notifications,
        SettingsTab::Links,
        SettingsTab::Integration,
        SettingsTab::Advanced,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::Main => "Основное",
            SettingsTab::Conflicts => "Конфликты",
            SettingsTab::Safety => "Безопасность",
            SettingsTab::Excludes => "Исключения",
            SettingsTab::Notifications => "Уведомления",
            SettingsTab::Links => "Ссылки",
            SettingsTab::Integration => "Интеграция",
            SettingsTab::Advanced => "Дополнительно",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::Main => "Расписание, наблюдение за файлами, пути и автоматизация.",
            SettingsTab::Conflicts => {
                "Что делать, если один и тот же файл изменён локально и в облаке."
            }
            SettingsTab::Safety => "Ограничения на удаление и защита от зависших проходов.",
            SettingsTab::Excludes => "Шаблоны файлов и папок, которые не нужно синхронизировать.",
            SettingsTab::Notifications => {
                "Системные уведомления о синхронизации, ошибках и конфликтах."
            }
            SettingsTab::Links => "Публичные ссылки на файлы из контекстного меню.",
            SettingsTab::Integration => "Интеграция с проводником и рабочим столом.",
            SettingsTab::Advanced => "Редко изменяемые параметры подключения rclone.",
        }
    }
}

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

    /// Боковое меню разделов настроек.
    pub fn ui_sidebar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.visuals().dark_mode);
        ui.label(egui::RichText::new("РАЗДЕЛЫ").size(11.0).color(p.muted));
        ui.add_space(6.0);
        for tab in SettingsTab::ALL {
            if theme::nav_item(ui, tab.label(), self.tab == tab).clicked() {
                self.tab = tab;
            }
            ui.add_space(4.0);
        }
    }

    /// Заголовок раздела и его карточки (без бокового меню и прокрутки).
    pub fn ui_content(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.visuals().dark_mode);
        ui.label(
            egui::RichText::new(self.tab.label())
                .size(22.0)
                .color(p.text),
        );
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(self.tab.subtitle())
                .size(13.0)
                .color(p.muted),
        );
        ui.add_space(14.0);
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

    /// Компактный вариант для страницы «Параметры» мастера установки:
    /// слева меню разделов, справа карточки (прокрутка — внешняя).
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_top(|ui| {
            let height = ui.available_height().min(640.0).max(320.0);
            ui.allocate_ui_with_layout(
                egui::vec2(170.0, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.ui_sidebar(ui);
                },
            );
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                self.ui_content(ui);
            });
        });
    }

    fn ui_main(&mut self, ui: &mut egui::Ui) {
        theme::card(
            ui,
            "Расписание и нагрузка",
            "Полная проверка идёт по интервалу; число передач и проверок ограничивает нагрузку на диск и сеть.",
            |ui| {
                theme::row_number(
                    ui,
                    "Интервал полной проверки",
                    "Как часто запускается полный обход всех папок. Наблюдатель синхронизирует изменения сразу.",
                    &mut self.interval_min,
                    1..=1440,
                    " мин",
                    130.0,
                );
                theme::row_number(
                    ui,
                    "Одновременных передач",
                    "Сколько файлов передаётся параллельно. 2–4 — безопасно для HDD.",
                    &mut self.transfers,
                    1..=32,
                    "",
                    130.0,
                );
                theme::row_number(
                    ui,
                    "Параллельных проверок",
                    "Число одновременных проверок файлов.",
                    &mut self.checkers,
                    1..=64,
                    "",
                    130.0,
                );
                theme::row_number(
                    ui,
                    "Запросов к API в секунду",
                    "У Яндекса около 5 запросов/с; 4 — безопасное значение (0 — без ограничения).",
                    &mut self.tpslimit,
                    0..=50,
                    "",
                    130.0,
                );
                theme::row_text(
                    ui,
                    "Лимит скорости",
                    "Пусто — без лимита. Например: 10M.",
                    &mut self.bwlimit,
                    "без лимита, например 10M",
                    230.0,
                );
                theme::row_text(
                    ui,
                    "Окно сравнения времени",
                    "Допуск при сравнении времени изменения файлов, например 2s.",
                    &mut self.modify_window,
                    "например 2s",
                    230.0,
                );
            },
        );
        ui.add_space(12.0);
        theme::card(
            ui,
            "Отслеживание изменений",
            "Наблюдатель за локальными папками запускает синхронизацию сразу после правок.",
            |ui| {
                theme::row_toggle(
                    ui,
                    "Отслеживать переименования",
                    "Сохраняет историю при переименовании файлов и папок.",
                    &mut self.track_renames,
                );
                if self.track_renames {
                    theme::row_combo(
                        ui,
                        "Стратегия переименований",
                        "modtime использует время изменения и не читает файлы; hash считает md5.",
                        "rename-strategy",
                        RENAME_STRATEGY_VALUES,
                        &mut self.track_renames_strategy,
                        340.0,
                    );
                    if self.track_renames_strategy == "hash" {
                        theme::callout(
                            ui,
                            "hash перечитывает все файлы для md5 на каждом цикле — на HDD это сильно нагружает диск. Рекомендуется modtime.",
                            true,
                        );
                        ui.add_space(8.0);
                    }
                }
                theme::row_toggle(
                    ui,
                    "Наблюдать за файлами",
                    "Мгновенная синхронизация изменений (inotify / FSEvents / ReadDirectoryChangesW).",
                    &mut self.watch,
                );
                if self.watch {
                    theme::row_number(
                        ui,
                        "Задержка наблюдения",
                        "Пауза после последнего изменения перед запуском синхронизации.",
                        &mut self.watch_debounce_ms,
                        500..=60_000,
                        " мс",
                        140.0,
                    );
                    theme::row_number(
                        ui,
                        "Пауза между циклами наблюдения",
                        "Минимальный интервал между частичными циклами одной папки.",
                        &mut self.watch_cooldown_seconds,
                        30..=3600,
                        " с",
                        140.0,
                    );
                }
            },
        );
        ui.add_space(12.0);
        theme::card(
            ui,
            "Локальная папка",
            "Где хранится локальная копия выбранных папок облака.",
            |ui| {
                theme::row_text(
                    ui,
                    "Локальный каталог",
                    "Полный путь к папке синхронизации.",
                    &mut self.local_root,
                    "например F:\\YandexDisk",
                    340.0,
                );
                theme::row_text(
                    ui,
                    "Точка монтирования",
                    "Если папка на отдельном диске — демон не начнёт работу, пока диск не смонтирован. На Windows не используется.",
                    &mut self.require_mount,
                    "пусто — не проверять",
                    240.0,
                );
            },
        );
        ui.add_space(12.0);
        theme::card(
            ui,
            "Автоматизация",
            "Обновления, пустые папки и запуск службы при входе в систему.",
            |ui| {
                theme::row_toggle(
                    ui,
                    "Проверять обновления раз в сутки",
                    "Ежедневная фоновая проверка GitHub Releases; установка — только по подтверждению.",
                    &mut self.update_auto_check,
                );
                theme::row_toggle(
                    ui,
                    "Синхронизировать пустые папки",
                    "Создавать и хранить пустые каталоги в облаке.",
                    &mut self.create_empty_dirs,
                );
                theme::row_toggle(
                    ui,
                    "Удалять в облаке при очистке локальной папки",
                    "Если удалить всю папку локально, она удалится и в облаке. Отключайте, если боитесь случайного удаления.",
                    &mut self.delete_empty_folders,
                );
                theme::row_toggle(
                    ui,
                    "Запускать службу при входе",
                    "Демон синхронизации и индикатор запускаются автоматически.",
                    &mut self.autostart,
                );
            },
        );
    }

    fn ui_conflicts(&mut self, ui: &mut egui::Ui) {
        let _ = theme::card(
            ui,
            "Политика разрешения конфликтов",
            "Конфликт возникает, когда один файл изменён и локально, и в облаке.",
            |ui| {
                theme::row_combo(
                    ui,
                    "Побеждает",
                    "Какая версия файла считается основной.",
                    "conflict-resolve",
                    CONFLICT_VALUES,
                    &mut self.conflict_resolve,
                    300.0,
                );
                theme::row_combo(
                    ui,
                    "Проигравший",
                    "Что делать с проигравшей копией файла.",
                    "conflict-loser",
                    LOSER_VALUES,
                    &mut self.conflict_loser,
                    320.0,
                );
                if self.conflict_loser == "pathname" {
                    theme::row_text(
                        ui,
                        "Суффикс",
                        "Добавляется к имени проигравшей копии.",
                        &mut self.conflict_suffix,
                        "conflict",
                        180.0,
                    );
                }
                theme::callout(
                    ui,
                    "«Удалить» оставляет одну актуальную версию без дубликатов: проигравший файл уходит в корзину облака.",
                    false,
                );
            },
        );
    }

    fn ui_safety(&mut self, ui: &mut egui::Ui) {
        theme::card(
            ui,
            "Защита от массовых удалений",
            "Ограничивает число и объём удаляемых файлов за один проход. 0 означает «без ограничения».",
            |ui| {
                theme::row_number(
                    ui,
                    "Максимум удалений за проход",
                    "Число файлов, а не проценты.",
                    &mut self.max_delete,
                    0..=100_000,
                    " файлов",
                    150.0,
                );
                theme::row_text(
                    ui,
                    "Максимум удаляемого объёма",
                    "Например 1G; пусто — без ограничения.",
                    &mut self.max_delete_size,
                    "например 1G",
                    150.0,
                );
                theme::row_text(
                    ui,
                    "Возраст блокировки bisync",
                    "Блокировка старше этого времени считается устаревшей, например 2m.",
                    &mut self.max_lock,
                    "например 2m",
                    150.0,
                );
            },
        );
        ui.add_space(12.0);
        theme::card(
            ui,
            "Пропуски и зависшие проходы",
            "Повреждённые файлы исключаются после нескольких ошибок, а зависший rclone останавливается watchdog-таймером.",
            |ui| {
                theme::row_number(
                    ui,
                    "Попыток до исключения файла",
                    "После стольких ошибок файл исключается из прохода, чтобы не блокировать всю папку.",
                    &mut self.skip_after_failures,
                    1..=100,
                    " попыток",
                    150.0,
                );
                theme::row_number(
                    ui,
                    "Максимальная длительность прохода",
                    "Проход дольше этого времени прерывается.",
                    &mut self.max_run_minutes,
                    1..=1440,
                    " мин",
                    150.0,
                );
                theme::row_number(
                    ui,
                    "Остановка при отсутствии прогресса",
                    "Если прогресса нет дольше этого времени, проход останавливается.",
                    &mut self.stall_minutes,
                    1..=120,
                    " мин",
                    150.0,
                );
            },
        );
    }

    fn ui_excludes(&mut self, ui: &mut egui::Ui) {
        theme::card(
            ui,
            "Шаблоны исключений",
            "Файлы и папки, которые не синхронизируются. По одному шаблону в строке.",
            |ui| {
                let p = theme::palette(ui.visuals().dark_mode);
                ui.add(
                    egui::TextEdit::multiline(&mut self.excludes)
                        .desired_rows(12)
                        .desired_width(f32::INFINITY)
                        .code_editor()
                        .margin(egui::Margin::same(10)),
                );
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Добавить готовые наборы:")
                        .size(12.0)
                        .color(p.muted),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if theme::button(ui, "Зависимости", theme::ButtonKind::Secondary).clicked()
                    {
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
                    if theme::button(ui, "Сборка", theme::ButtonKind::Secondary).clicked() {
                        add_lines(
                            &mut self.excludes,
                            &["**/dist/**", "**/build/**", "**/_toolchain/**"],
                        );
                    }
                    if theme::button(ui, "Временные", theme::ButtonKind::Secondary).clicked()
                    {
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
            },
        );
    }

    fn ui_notifications(&mut self, ui: &mut egui::Ui) {
        theme::card(
            ui,
            "Уведомления",
            "Показываются через системный центр уведомлений Windows.",
            |ui| {
                theme::row_toggle(
                    ui,
                    "Сообщать о завершении синхронизации",
                    "Когда проход завершился и изменения переданы.",
                    &mut self.notify_done,
                );
                theme::row_toggle(
                    ui,
                    "Сообщать об ошибках",
                    "При ошибке синхронизации или потере связи с облаком.",
                    &mut self.notify_errors,
                );
                theme::row_toggle(
                    ui,
                    "Сообщать о конфликтах",
                    "Если rclone обнаружил конфликт версий файла.",
                    &mut self.notify_conflicts,
                );
                theme::callout(
                    ui,
                    "Кнопка «Завершить и передать» всегда сообщает о завершении синхронизации.",
                    false,
                );
            },
        );
    }

    fn ui_links(&mut self, ui: &mut egui::Ui) {
        theme::card(
            ui,
            "Публичные ссылки",
            "Пункт «Яндекс.Диск» в контекстном меню проводника (и в плазмоиде на Linux).",
            |ui| {
                theme::row_toggle(
                    ui,
                    "Включить публичные ссылки",
                    "Добавляет действие «Создать публичную ссылку» в контекстное меню.",
                    &mut self.links_enabled,
                );
                ui.add_enabled_ui(self.links_enabled, |ui| {
                    theme::row_toggle(
                        ui,
                        "Копировать ссылку в буфер обмена",
                        "После создания ссылка сразу готова для вставки.",
                        &mut self.links_copy,
                    );
                    theme::row_toggle(
                        ui,
                        "Показывать уведомление о ссылке",
                        "Всплывающее уведомление с результатом операции.",
                        &mut self.links_notify,
                    );
                    theme::row_toggle(
                        ui,
                        "Загружать файл в облако перед публикацией",
                        "Если файл ещё не синхронизирован, он сначала загружается в облако.",
                        &mut self.links_upload,
                    );
                    theme::row_text(
                        ui,
                        "Remote для ссылок",
                        "Пусто — используется основной remote.",
                        &mut self.links_remote,
                        "например yandex-oauth",
                        230.0,
                    );
                });
                theme::callout(
                    ui,
                    "Ссылка создаётся через rclone link. Файл вне папки синхронизации при необходимости сначала загружается в облако.",
                    false,
                );
            },
        );
    }

    fn ui_integration(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_os = "macos") {
            theme::card(
                ui,
                "Интеграция",
                "На macOS пункт Finder и индикатор в строке меню настраиваются мастером установки.",
                |ui| {
                    theme::hint(ui, "Дополнительных параметров интеграции нет.");
                },
            );
            return;
        }
        if cfg!(windows) {
            theme::card(
                ui,
                "Интеграция с проводником",
                "Быстрый доступ к публичным ссылкам и ярлык на рабочем столе.",
                |ui| {
                    theme::row_toggle(
                        ui,
                        "Пункт в контекстном меню проводника",
                        "Пункт «Яндекс.Диск» для файлов и папок в контекстном меню Windows.",
                        &mut self.dolphin,
                    );
                    theme::row_toggle(
                        ui,
                        "Ярлык на рабочем столе",
                        "Создаётся мастером установки; параметр сохраняется для следующих установок.",
                        &mut self.desktop_shortcut,
                    );
                    theme::callout(
                        ui,
                        "Пункт контекстного меню применяется сразу при сохранении настроек. Ярлык на рабочем столе создаётся мастером установки.",
                        false,
                    );
                },
            );
            return;
        }
        theme::card(
            ui,
            "Интеграция с рабочим столом",
            "Виджет панели KDE, пункт Dolphin и ярлык на рабочем столе.",
            |ui| {
                theme::row_toggle(
                    ui,
                    "Показывать виджет в панели KDE",
                    "Виджет «Яндекс.Диск» на панели Plasma.",
                    &mut self.panel_widget,
                );
                theme::row_toggle(
                    ui,
                    "Пункт «Яндекс.Диск — ссылка» в Dolphin",
                    "Создание публичных ссылок из контекстного меню Dolphin.",
                    &mut self.dolphin,
                );
                theme::row_toggle(
                    ui,
                    "Создать ярлык на рабочем столе",
                    "Ярлык создаётся установщиком.",
                    &mut self.desktop_shortcut,
                );
                theme::callout(
                    ui,
                    "Эти пункты применяются установщиком. Виджет панели — это сам плазмоид; пункт Dolphin создаёт публичные ссылки из контекстного меню.",
                    false,
                );
            },
        );
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui) {
        theme::card(
            ui,
            "Подключение rclone",
            "Меняйте remote и подкаталог только если понимаете, что делаете: это меняет источник синхронизации.",
            |ui| {
                theme::row_text(
                    ui,
                    "rclone remote",
                    "Имя remote из rclone.conf.",
                    &mut self.remote,
                    "yandex",
                    210.0,
                );
                theme::row_text(
                    ui,
                    "Подкаталог в облаке",
                    "Пусто — корень remote.",
                    &mut self.remote_root,
                    "пусто — корень remote",
                    240.0,
                );
                theme::callout(
                    ui,
                    "При смене remote или подкаталога кэш облачных папок сбрасывается.",
                    true,
                );
            },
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
