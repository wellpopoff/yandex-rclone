//! Современная тема оформления панели и мастера (в духе Windows 11 Fluent).
//!
//! Поддерживает светлую/тёмную палитру, автоопределение темы Windows и
//! сохранение выбора пользователя в `ui.json` (контракт `config.json`
//! не затрагивается).

use std::path::PathBuf;

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Margin, Response, Sense, Stroke,
    TextStyle,
};
use serde_json::{json, Value};
use yandex_rclone_core::paths;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeMode {
    #[default]
    Auto,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn all() -> [(Self, &'static str); 3] {
        [
            (Self::Auto, "Авто"),
            (Self::Light, "Светлая"),
            (Self::Dark, "Тёмная"),
        ]
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub card: Color32,
    pub card_alt: Color32,
    pub input_bg: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
    pub toggle_knob: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color32::from_rgb(13, 21, 18),
            card: Color32::from_rgb(21, 32, 26),
            card_alt: Color32::from_rgb(29, 44, 36),
            input_bg: Color32::from_rgb(15, 26, 21),
            hover: Color32::from_rgb(38, 58, 48),
            border: Color32::from_rgb(42, 64, 52),
            border_strong: Color32::from_rgb(59, 89, 73),
            text: Color32::from_rgb(230, 242, 235),
            muted: Color32::from_rgb(143, 169, 156),
            accent: Color32::from_rgb(107, 191, 154),
            accent_hover: Color32::from_rgb(138, 212, 179),
            accent_soft: Color32::from_rgba_unmultiplied(107, 191, 154, 48),
            on_accent: Color32::from_rgb(11, 32, 24),
            danger: Color32::from_rgb(224, 133, 142),
            danger_soft: Color32::from_rgba_unmultiplied(224, 133, 142, 34),
            success: Color32::from_rgb(92, 196, 152),
            success_soft: Color32::from_rgba_unmultiplied(92, 196, 152, 32),
            warning: Color32::from_rgb(224, 177, 90),
            warning_soft: Color32::from_rgba_unmultiplied(224, 177, 90, 32),
            toggle_knob: Color32::from_rgb(255, 255, 255),
        }
    } else {
        Palette {
            bg: Color32::from_rgb(243, 248, 245),
            card: Color32::from_rgb(255, 255, 255),
            card_alt: Color32::from_rgb(238, 246, 241),
            input_bg: Color32::from_rgb(255, 255, 255),
            hover: Color32::from_rgb(227, 240, 233),
            border: Color32::from_rgb(215, 232, 223),
            border_strong: Color32::from_rgb(184, 212, 197),
            text: Color32::from_rgb(30, 45, 38),
            muted: Color32::from_rgb(95, 122, 110),
            accent: Color32::from_rgb(79, 157, 122),
            accent_hover: Color32::from_rgb(62, 134, 104),
            accent_soft: Color32::from_rgba_unmultiplied(79, 157, 122, 38),
            on_accent: Color32::from_rgb(255, 255, 255),
            danger: Color32::from_rgb(192, 80, 90),
            danger_soft: Color32::from_rgba_unmultiplied(192, 80, 90, 26),
            success: Color32::from_rgb(47, 158, 107),
            success_soft: Color32::from_rgba_unmultiplied(47, 158, 107, 26),
            warning: Color32::from_rgb(183, 121, 31),
            warning_soft: Color32::from_rgba_unmultiplied(183, 121, 31, 28),
            toggle_knob: Color32::from_rgb(255, 255, 255),
        }
    }
}

fn ui_state_path() -> PathBuf {
    paths::share_dir().join("ui.json")
}

/// Тема Windows: `AppsUseLightTheme == 0` — тёмная. При ошибке — тёмная.
#[cfg(windows)]
pub fn system_is_dark() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            KEY_READ,
        )
        .ok()
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme").ok())
        .map(|value| value == 0)
        .unwrap_or(true)
}

#[cfg(not(windows))]
pub fn system_is_dark() -> bool {
    true
}

pub fn load_mode() -> ThemeMode {
    std::fs::read_to_string(ui_state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value
                .get("theme")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .map(|value| match value.as_str() {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            _ => ThemeMode::Auto,
        })
        .unwrap_or(ThemeMode::Auto)
}

pub fn save_mode(mode: ThemeMode) {
    let path = ui_state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({
            "theme": match mode {
                ThemeMode::Auto => "auto",
                ThemeMode::Light => "light",
                ThemeMode::Dark => "dark",
            }
        }))
        .unwrap_or_else(|_| "{\"theme\":\"auto\"}".into())
    );
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = yandex_rclone_core::replace_file(&tmp, &path);
    }
}

pub fn is_dark(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::Auto => system_is_dark(),
    }
}

fn build_visuals(dark: bool) -> egui::Visuals {
    let p = palette(dark);
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = dark;
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(p.muted);
    visuals.panel_fill = p.bg;
    visuals.window_fill = p.card;
    visuals.window_stroke = Stroke::new(1.0, p.border);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.extreme_bg_color = p.input_bg;
    visuals.text_edit_bg_color = Some(p.input_bg);
    visuals.faint_bg_color = p.card_alt;
    visuals.hyperlink_color = p.accent;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.danger;
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = p.bg;
    widgets.noninteractive.weak_bg_fill = p.card;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    widgets.noninteractive.corner_radius = CornerRadius::same(10);

    widgets.inactive.bg_fill = p.input_bg;
    widgets.inactive.weak_bg_fill = p.card_alt;
    widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    widgets.inactive.corner_radius = CornerRadius::same(8);

    widgets.hovered.bg_fill = p.input_bg;
    widgets.hovered.weak_bg_fill = p.hover;
    widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    widgets.hovered.corner_radius = CornerRadius::same(8);

    widgets.active.bg_fill = p.input_bg;
    widgets.active.weak_bg_fill = p.card_alt;
    widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    widgets.active.fg_stroke = Stroke::new(1.0, p.text);
    widgets.active.corner_radius = CornerRadius::same(8);

    widgets.open.bg_fill = p.input_bg;
    widgets.open.weak_bg_fill = p.hover;
    widgets.open.bg_stroke = Stroke::new(1.0, p.border_strong);
    widgets.open.fg_stroke = Stroke::new(1.0, p.text);
    widgets.open.corner_radius = CornerRadius::same(8);
    visuals
}

/// Применяет палитру и типографику к контексту egui.
pub fn apply(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    ctx.set_visuals_of(egui::Theme::Dark, build_visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, build_visuals(false));
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size = egui::vec2(40.0, 30.0);
        style.spacing.window_margin = Margin::same(14);
        style.spacing.menu_margin = Margin::same(8);
        style.spacing.combo_width = 220.0;
        style.spacing.text_edit_width = 220.0;
        style.spacing.icon_width = 16.0;
        style.spacing.icon_width_inner = 10.0;
        style.spacing.scroll.bar_width = 8.0;
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(24.0, FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        );
    });
}

// ---------- виджеты ----------

pub fn card_frame(ui: &egui::Ui) -> egui::Frame {
    let p = palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
}

/// Карточка с заголовком и пояснением.
pub fn card<R>(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let p = palette(ui.visuals().dark_mode);
    card_frame(ui)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(title).size(16.0).color(p.text));
            if !subtitle.is_empty() {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(subtitle).size(12.5).color(p.muted));
            }
            ui.add_space(8.0);
            let line = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [
                    egui::pos2(line.left(), line.top()),
                    egui::pos2(line.right(), line.top()),
                ],
                Stroke::new(1.0, p.border),
            );
            ui.add_space(10.0);
            add(ui)
        })
        .inner
}

/// Строка настройки: название и описание слева, контрол справа.
pub fn setting_row<R>(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    control_width: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let p = palette(ui.visuals().dark_mode);
    let mut result: Option<R> = None;
    ui.horizontal(|ui| {
        let total = ui.available_width();
        let text_width = (total - control_width - 18.0).max(140.0);
        ui.vertical(|ui| {
            ui.set_width(text_width);
            ui.label(egui::RichText::new(title).size(14.0).color(p.text));
            if !description.is_empty() {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(description).size(12.0).color(p.muted));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            result = Some(add(ui));
        });
    });
    ui.add_space(4.0);
    let line = ui.available_rect_before_wrap();
    ui.painter().line_segment(
        [
            egui::pos2(line.left(), line.top()),
            egui::pos2(line.right(), line.top()),
        ],
        Stroke::new(1.0, p.border.gamma_multiply(0.6)),
    );
    ui.add_space(6.0);
    result.expect("setting_row control closure must run once")
}

pub fn hint(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui.visuals().dark_mode);
    ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
}

pub fn callout(ui: &mut egui::Ui, text: &str, warning: bool) {
    let p = palette(ui.visuals().dark_mode);
    let (fg, bg) = if warning {
        (p.warning, p.warning_soft)
    } else {
        (p.accent_hover, p.accent_soft)
    };
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, fg.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).size(12.5).color(fg));
        });
}

pub fn error_callout(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(p.danger_soft)
        .stroke(Stroke::new(1.0, p.danger.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).size(13.0).color(p.danger));
        });
}

pub fn success_callout(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(p.success_soft)
        .stroke(Stroke::new(1.0, p.success.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).size(13.0).color(p.success));
        });
}

/// Анимированный переключатель-тумблер.
pub fn toggle(ui: &mut egui::Ui, value: &mut bool) -> Response {
    let enabled = ui.is_enabled();
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(42.0, 24.0), Sense::click());
    if response.clicked() && enabled {
        *value = !*value;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = palette(ui.visuals().dark_mode);
        let t = ui.ctx().animate_bool_responsive(response.id, *value);
        let active = *value;
        let mut bg = if active {
            if response.hovered() && enabled {
                p.accent_hover
            } else {
                p.accent
            }
        } else if response.hovered() && enabled {
            p.hover
        } else {
            p.card_alt
        };
        if !enabled {
            bg = bg.gamma_multiply(0.55);
        }
        ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
        if !active {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(12),
                Stroke::new(1.0, p.border_strong),
                egui::StrokeKind::Inside,
            );
        }
        let radius = 8.5;
        let min_x = rect.left() + radius + 3.5;
        let max_x = rect.right() - radius - 3.5;
        let knob_x = min_x + (max_x - min_x) * t;
        let knob = egui::pos2(knob_x, rect.center().y);
        ui.painter().circle_filled(
            knob + egui::vec2(0.0, 1.0),
            radius,
            Color32::from_black_alpha(40),
        );
        ui.painter().circle_filled(knob, radius, p.toggle_knob);
        if enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    response
}

pub fn row_toggle(ui: &mut egui::Ui, title: &str, description: &str, value: &mut bool) -> Response {
    setting_row(ui, title, description, 54.0, |ui| toggle(ui, value))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
}

pub fn button(ui: &mut egui::Ui, text: &str, kind: ButtonKind) -> Response {
    let p = palette(ui.visuals().dark_mode);
    let enabled = ui.is_enabled();
    let font = FontId::new(14.0, FontFamily::Proportional);
    let text_color = match kind {
        ButtonKind::Primary => p.on_accent,
        ButtonKind::Secondary | ButtonKind::Ghost => p.text,
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), text_color);
    let padding_x = match kind {
        ButtonKind::Ghost => 10.0,
        _ => 16.0,
    };
    let desired = egui::vec2(
        galley.size().x + padding_x * 2.0,
        (galley.size().y + 16.0).max(34.0),
    );
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() && enabled;
        let pressed = response.is_pointer_button_down_on() && enabled;
        let fill = if !enabled {
            match kind {
                ButtonKind::Primary => p.accent_soft,
                ButtonKind::Secondary => p.card_alt,
                ButtonKind::Ghost => Color32::TRANSPARENT,
            }
        } else {
            match kind {
                ButtonKind::Primary => {
                    if pressed {
                        p.accent_hover.gamma_multiply(0.85)
                    } else if hovered {
                        p.accent_hover
                    } else {
                        p.accent
                    }
                }
                ButtonKind::Secondary => {
                    if pressed {
                        p.border
                    } else if hovered {
                        p.hover
                    } else {
                        p.card_alt
                    }
                }
                ButtonKind::Ghost => {
                    if pressed || hovered {
                        p.hover
                    } else {
                        Color32::TRANSPARENT
                    }
                }
            }
        };
        let corner = CornerRadius::same(9);
        if kind != ButtonKind::Ghost || hovered {
            ui.painter().rect_filled(rect, corner, fill);
        }
        if kind == ButtonKind::Secondary {
            ui.painter().rect_stroke(
                rect,
                corner,
                Stroke::new(1.0, if enabled { p.border_strong } else { p.border }),
                egui::StrokeKind::Inside,
            );
        }
        let color = if enabled { text_color } else { p.muted };
        let text_galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
        ui.painter().galley(
            egui::pos2(
                rect.center().x - text_galley.size().x / 2.0,
                rect.center().y - text_galley.size().y / 2.0,
            ),
            text_galley,
            color,
        );
        if enabled && hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    response
}

/// Плоская вкладка-«пилюля» для верхней панели или компактной навигации.
pub fn tab_pill(ui: &mut egui::Ui, label: &str, selected: bool) -> Response {
    let p = palette(ui.visuals().dark_mode);
    let enabled = ui.is_enabled();
    let font = FontId::new(13.5, FontFamily::Proportional);
    let color = if selected { p.accent_hover } else { p.muted };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), color);
    let desired = egui::vec2(galley.size().x + 24.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() && enabled;
        let fill = if selected {
            p.accent_soft
        } else if hovered {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
        }
        if selected {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(9),
                Stroke::new(1.0, p.accent.gamma_multiply(0.45)),
                egui::StrokeKind::Inside,
            );
        }
        let text_color = if selected {
            p.accent_hover
        } else if hovered {
            p.text
        } else {
            p.muted
        };
        let text_galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font, text_color);
        ui.painter().galley(
            egui::pos2(
                rect.center().x - text_galley.size().x / 2.0,
                rect.center().y - text_galley.size().y / 2.0,
            ),
            text_galley,
            text_color,
        );
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    response
}

/// Пункт бокового меню настроек.
pub fn nav_item(ui: &mut egui::Ui, label: &str, selected: bool) -> Response {
    let p = palette(ui.visuals().dark_mode);
    let enabled = ui.is_enabled();
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 38.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() && enabled;
        if selected {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), p.accent_soft);
            let bar = egui::Rect::from_min_size(
                egui::pos2(rect.left(), rect.top() + 8.0),
                egui::vec2(3.0, rect.height() - 16.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), p.accent);
        } else if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), p.hover);
        }
        let color = if selected { p.text } else { p.muted };
        let galley = ui.painter().layout_no_wrap(
            label.to_string(),
            FontId::new(14.0, FontFamily::Proportional),
            color,
        );
        ui.painter().galley(
            egui::pos2(rect.left() + 16.0, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    response
}

/// Сегментированный переключатель (например, тема: Авто/Светлая/Тёмная).
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let p = palette(ui.visuals().dark_mode);
    let enabled = ui.is_enabled();
    let font = FontId::new(12.5, FontFamily::Proportional);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), p.text)
        })
        .collect();
    let seg_widths: Vec<f32> = galleys
        .iter()
        .map(|galley| galley.size().x + 22.0)
        .collect();
    let total_width: f32 = seg_widths.iter().sum::<f32>() + 6.0;
    let height = 30.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(total_width, height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(9),
        if ui.visuals().dark_mode {
            p.card_alt
        } else {
            p.card_alt
        },
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + 3.0;
    let mut clicked = None;
    for (index, (value, _)) in options.iter().enumerate() {
        let width = seg_widths[index];
        let seg = egui::Rect::from_min_size(
            egui::pos2(x, rect.top() + 3.0),
            egui::vec2(width, rect.height() - 6.0),
        );
        let selected = *value == current;
        let id = response.id.with(index);
        let seg_response = ui.interact(
            seg,
            id,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let hovered = seg_response.hovered() && enabled;
        if selected {
            ui.painter()
                .rect_filled(seg, CornerRadius::same(7), p.accent_soft);
            ui.painter().rect_stroke(
                seg,
                CornerRadius::same(7),
                Stroke::new(1.0, p.accent.gamma_multiply(0.5)),
                egui::StrokeKind::Inside,
            );
        } else if hovered {
            ui.painter()
                .rect_filled(seg, CornerRadius::same(7), p.hover);
        }
        let color = if selected {
            p.accent_hover
        } else if hovered {
            p.text
        } else {
            p.muted
        };
        let galley = ui
            .painter()
            .layout_no_wrap(options[index].1.to_string(), font.clone(), color);
        ui.painter().galley(
            egui::pos2(
                seg.center().x - galley.size().x / 2.0,
                seg.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
        if seg_response.clicked() && enabled && !selected {
            clicked = Some(*value);
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        x += width;
    }
    clicked
}

pub fn text_field(ui: &mut egui::Ui, value: &mut String, hint_text: &str, width: f32) -> Response {
    let _ = palette(ui.visuals().dark_mode);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint_text)
            .desired_width(width)
            .margin(Margin::symmetric(10, 7)),
    )
}

pub fn number_field(
    ui: &mut egui::Ui,
    value: &mut i64,
    range: std::ops::RangeInclusive<i64>,
    suffix: &str,
    width: f32,
) -> Response {
    ui.add_sized(
        [width, 32.0],
        egui::DragValue::new(value)
            .range(range)
            .speed(1.0)
            .suffix(suffix),
    )
}

pub fn combo_str(
    ui: &mut egui::Ui,
    id_salt: &str,
    options: &[(&str, &str)],
    current: &mut String,
    width: f32,
) -> bool {
    let label = options
        .iter()
        .find(|(value, _)| *value == current.as_str())
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| current.clone());
    let mut changed = false;
    egui::ComboBox::from_id_salt(id_salt)
        .width(width)
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (value, label) in options {
                let selected = current.as_str() == *value;
                if ui.selectable_label(selected, *label).clicked() && !selected {
                    *current = (*value).to_string();
                    changed = true;
                }
            }
        });
    changed
}

pub fn row_combo(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    id_salt: &str,
    options: &[(&str, &str)],
    current: &mut String,
    width: f32,
) -> bool {
    setting_row(ui, title, description, width + 18.0, |ui| {
        combo_str(ui, id_salt, options, current, width)
    })
}

pub fn row_text(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    value: &mut String,
    hint_text: &str,
    width: f32,
) -> Response {
    setting_row(ui, title, description, width + 14.0, |ui| {
        text_field(ui, value, hint_text, width)
    })
}

pub fn row_number(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    value: &mut i64,
    range: std::ops::RangeInclusive<i64>,
    suffix: &str,
    width: f32,
) -> Response {
    setting_row(ui, title, description, width + 14.0, |ui| {
        number_field(ui, value, range, suffix, width)
    })
}
