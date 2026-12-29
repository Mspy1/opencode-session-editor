#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod ai_ui;
mod app;
mod db;
mod model;
#[cfg(test)]
mod test_support;
mod transfer;
mod ui;

use app::EditorApp;
use std::path::PathBuf;

fn default_db_path() -> PathBuf {
    if let Ok(path) = std::env::var("OPENCODE_DB") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sidecar = dir.join("opencode.db");
            if sidecar.is_file() {
                return sidecar;
            }
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("opencode")
        .join("opencode.db")
}

fn main() -> eframe::Result {
    let db_path = default_db_path();
    let app = if !db_path.is_file() {
        EditorApp::with_error(
            db_path.clone(),
            format!("Database file not found: {}", db_path.display()),
        )
    } else {
        match db::open_db(&db_path) {
            Ok(conn) => EditorApp::new(conn, db_path.clone()),
            Err(e) => EditorApp::with_error(
                db_path.clone(),
                format!("Could not open the database: {}", db::friendly_error(&e)),
            ),
        }
    };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([800.0, 500.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("valid app icon"),
            ),
        ..Default::default()
    };

    eframe::run_native(
        "OpenCode Session Editor",
        options,
        Box::new(move |cc| {
            ui::apply_theme(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
