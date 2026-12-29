#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod ai_ui;
mod app;
mod db;
mod model;
#[cfg(test)]
mod test_support;
mod theme;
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
    let mut app = if !db_path.is_file() {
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

    let icon = std::sync::Arc::new(
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
            .expect("valid app icon"),
    );
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        // Flat UI surfaces do not need per-fragment gradient dithering.
        dithering: false,
        glow_options: eframe::egui_glow::GlowConfiguration {
            hardware_acceleration: eframe::egui_glow::HardwareAcceleration::Preferred,
            vsync: true,
            ..Default::default()
        },
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([800.0, 500.0])
            .with_icon(icon.clone()),
        ..Default::default()
    };

    eframe::run_native(
        "OpenCode Session Editor",
        options,
        Box::new(move |cc| {
            use eframe::glow::{self, HasContext};
            if let Some(gl) = &cc.gl {
                // SAFETY: eframe makes this context current for the creation callback.
                let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
                app.renderer = format!("OpenGL · {renderer}");
                if std::env::args_os().any(|arg| arg == "--graphics-info") {
                    println!("{}", app.renderer);
                    cc.egui_ctx
                        .send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                }
            }
            ui::apply_theme(&cc.egui_ctx);
            let image = eframe::egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            app.icon = Some(cc.egui_ctx.load_texture(
                "app-icon",
                image,
                eframe::egui::TextureOptions::LINEAR,
            ));
            Ok(Box::new(app))
        }),
    )
}
