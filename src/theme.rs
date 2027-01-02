use eframe::egui::{self, Color32, RichText, Stroke};

use std::path::{Path, PathBuf};

pub fn settings_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(p).join("OpenCodeSessionEditor").join("theme"))
}

pub fn load_dark(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|s| s.trim() == "dark")
}

pub fn save_dark(path: &Path, dark: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, if dark { "dark" } else { "light" })
}

pub fn backup_keep_path() -> Option<PathBuf> {
    settings_path().and_then(|p| p.parent().map(|d| d.join("backup_keep")))
}

pub fn load_backup_keep() -> usize {
    backup_keep_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|n| *n <= 100)
        .unwrap_or(0)
}

pub fn save_backup_keep(keep: usize) -> std::io::Result<()> {
    let path = backup_keep_path().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "No settings directory")
    })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, keep.to_string())
}

pub fn backup_enabled_path() -> Option<PathBuf> {
    settings_path().and_then(|p| p.parent().map(|d| d.join("backups")))
}

fn read_backup_enabled(path: Option<&Path>) -> bool {
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .is_none_or(|s| s.trim() != "off")
}

fn write_backup_enabled(path: &Path, enabled: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, if enabled { "on" } else { "off" })
}

pub fn load_backup_enabled() -> bool {
    read_backup_enabled(backup_enabled_path().as_deref())
}

pub fn save_backup_enabled(enabled: bool) -> std::io::Result<()> {
    let path = backup_enabled_path().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "No settings directory")
    })?;
    write_backup_enabled(&path, enabled)
}

pub struct Palette {
    pub surface: Color32,
    pub bg_soft: Color32,
    pub border: Color32,
    pub border_soft: Color32,
    pub text_main: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub purple: Color32,
    pub purple_bg: Color32,
    pub green: Color32,
    pub green_bg: Color32,
    pub red: Color32,
    pub red_bg: Color32,
    pub amber: Color32,
    pub amber_bg: Color32,
}
pub static LIGHT: Palette = Palette {
    surface: Color32::WHITE,
    bg_soft: Color32::from_rgb(245, 247, 250),
    border: Color32::from_rgb(208, 216, 228),
    border_soft: Color32::from_rgb(228, 233, 241),
    text_main: Color32::from_rgb(29, 38, 56),
    text_muted: Color32::from_rgb(89, 103, 125),
    accent: Color32::from_rgb(73, 86, 204),
    accent_text: Color32::from_rgb(54, 66, 170),
    accent_soft: Color32::from_rgb(234, 238, 255),
    purple: Color32::from_rgb(102, 75, 158),
    purple_bg: Color32::from_rgb(244, 240, 253),
    green: Color32::from_rgb(25, 118, 78),
    green_bg: Color32::from_rgb(228, 245, 236),
    red: Color32::from_rgb(178, 54, 59),
    red_bg: Color32::from_rgb(255, 237, 237),
    amber: Color32::from_rgb(147, 90, 14),
    amber_bg: Color32::from_rgb(255, 244, 223),
};
pub static DARK: Palette = Palette {
    surface: Color32::from_rgb(30, 36, 49),
    bg_soft: Color32::from_rgb(20, 25, 35),
    border: Color32::from_rgb(70, 81, 103),
    border_soft: Color32::from_rgb(52, 62, 80),
    text_main: Color32::from_rgb(232, 237, 247),
    text_muted: Color32::from_rgb(169, 182, 204),
    accent: Color32::from_rgb(143, 155, 255),
    accent_text: Color32::from_rgb(181, 190, 255),
    accent_soft: Color32::from_rgb(48, 57, 91),
    purple: Color32::from_rgb(211, 186, 255),
    purple_bg: Color32::from_rgb(57, 47, 78),
    green: Color32::from_rgb(116, 219, 173),
    green_bg: Color32::from_rgb(25, 58, 49),
    red: Color32::from_rgb(255, 155, 159),
    red_bg: Color32::from_rgb(72, 40, 47),
    amber: Color32::from_rgb(255, 207, 130),
    amber_bg: Color32::from_rgb(70, 54, 34),
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

#[derive(Clone, Copy)]
pub enum ButtonKind {
    Primary(f32),
    Secondary,
    Compact,
    Accent,
    Tab(bool),
    Danger,
}

/// Keep egui's native interaction, focus and accessibility. Only animate the
/// background, so pressing a button never moves its hit area or its neighbors.
pub fn action_button(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    kind: ButtonKind,
) -> egui::Response {
    use ButtonKind::*;
    let p = palette(ui.visuals().dark_mode);
    let (size, width, height) = match kind {
        Primary(width) => (12.5, width, 32.),
        Compact => (11.5, 0., 26.),
        Tab(_) => (12., 72., 26.),
        _ => (12.5, 0., 30.),
    };
    let (base, hover, down, fg, line, highlight) = match kind {
        Primary(_) => (
            Color32::from_rgb(63, 74, 187),
            Color32::from_rgb(81, 94, 218),
            Color32::from_rgb(45, 54, 150),
            Color32::WHITE,
            Color32::TRANSPARENT,
            p.accent,
        ),
        Danger => (
            p.surface,
            p.red_bg,
            p.red_bg.lerp_to_gamma(p.red, 0.22),
            p.red,
            p.border_soft,
            p.red,
        ),
        Accent | Tab(true) => (
            p.accent_soft,
            p.accent_soft.lerp_to_gamma(p.accent, 0.13),
            p.accent_soft.lerp_to_gamma(p.accent, 0.28),
            p.accent_text,
            p.accent_soft,
            p.accent,
        ),
        _ => (
            p.surface,
            p.accent_soft,
            p.accent_soft.lerp_to_gamma(p.accent, 0.23),
            p.text_main,
            p.border,
            p.accent,
        ),
    };
    let label = RichText::new(text)
        .size(size)
        .color(if enabled { fg } else { p.text_muted });
    let label = if matches!(kind, Primary(_) | Tab(true)) {
        label.strong()
    } else {
        label
    };
    let surface = ui.painter().add(egui::Shape::Noop);
    let response = ui
        .add_enabled(
            enabled,
            egui::Button::new(label)
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .min_size(egui::vec2(width, height)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(response.rect) {
        let active = response.enabled();
        let pressed = active && response.is_pointer_button_down_on();
        let focused = active && response.has_focus();
        let amount = if active {
            ui.ctx()
                .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.10)
        } else {
            0.
        };
        let (rect, fill, border) = if !active {
            (response.rect, p.bg_soft, p.border_soft)
        } else if pressed {
            (
                response.rect.shrink(1.).translate(egui::vec2(0., 1.)),
                down,
                highlight,
            )
        } else {
            (
                response.rect.expand(amount * 0.7),
                base.lerp_to_gamma(hover, amount),
                if focused {
                    highlight
                } else {
                    line.lerp_to_gamma(highlight, amount)
                },
            )
        };
        ui.painter().set(
            surface,
            egui::epaint::RectShape::new(
                rect,
                8,
                fill,
                Stroke::new(if focused || pressed { 1.5 } else { 1. }, border),
                egui::StrokeKind::Inside,
            ),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_preference_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings/theme");
        assert!(!load_dark(&path));
        save_dark(&path, true).unwrap();
        assert!(load_dark(&path));
        save_dark(&path, false).unwrap();
        assert!(!load_dark(&path));
    }

    #[test]
    fn backup_toggle_preference_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings/backups");
        assert!(read_backup_enabled(None));
        assert!(read_backup_enabled(Some(&path)));
        write_backup_enabled(&path, false).unwrap();
        assert!(!read_backup_enabled(Some(&path)));
        write_backup_enabled(&path, true).unwrap();
        assert!(read_backup_enabled(Some(&path)));
    }
}
