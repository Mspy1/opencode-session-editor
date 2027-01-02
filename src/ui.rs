use crate::app::{Confirm, EditorApp, format_ms, kind_label, role_label, target_desc};
use crate::model::{MessageItem, TextTarget};
use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke};

use crate::files::FileTask;
use crate::library::Dialog;
use crate::theme::*;

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn sidebar_tab(ui: &mut egui::Ui, label: &str, active: bool, p: &Palette) -> egui::Response {
    let color = if active { p.accent_text } else { p.text_muted };
    let mut text = RichText::new(label).size(14.).color(color);
    if active {
        text = text.strong();
    }
    let response = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if active {
        let r = response.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left(), r.bottom() + 4.),
                egui::pos2(r.right(), r.bottom() + 4.),
            ],
            Stroke::new(2., p.accent),
        );
    }
    response
}

fn guard_close(app: &mut EditorApp, ctx: &egui::Context) {
    let writing = app.file_busy() || app.is_saving() || app.ai.has_active_apply();
    let jobs = app.ai.jobs.iter().any(|j| !j.is_finished());
    if ctx.input(|i| i.viewport().close_requested())
        && !app.allow_close
        && (writing || jobs || app.has_unsaved_changes())
    {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        app.confirm_close = true;
    }
    if app.confirm_close {
        let modal = egui::Modal::new(egui::Id::unique("confirm_close")).show(ctx, |ui| {
            ui.set_max_width(360.);
            ui.heading("Close editor?");
            if writing {
                ui.label("A save or file operation is still running. Wait for it to finish.");
            }
            if app.has_unsaved_changes() {
                ui.label("Your unsaved draft will be lost.");
            }
            if jobs {
                ui.label("Pending AI jobs and unapplied suggestions will be lost.");
            }
            ui.horizontal(|ui| {
                if secondary_button(ui, "Keep open", true) {
                    app.confirm_close = false;
                }
                if action_button(ui, "Close editor", !writing, ButtonKind::Danger).clicked() {
                    app.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        if modal.should_close() {
            app.confirm_close = false;
        }
    }
}

fn confirm_action(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(action) = app.confirm.clone() else {
        return;
    };
    let (title, body, label) = match &action {
        Confirm::DeleteSessions(ids) => {
            let n = ids.len();
            let title = if n == 1 { "Delete session" } else { "Delete sessions" };
            let backup_note = if app.backup_enabled {
                if n == 1 {
                    "A database backup is saved first."
                } else {
                    "One database backup is saved first."
                }
            } else {
                "No backup will be created."
            };
            let body = if n == 1 {
                format!("Delete the selected session and all of its messages?\n\n{backup_note}")
            } else {
                format!("Delete {n} selected sessions and all of their messages?\n\n{backup_note}")
            };
            (title.to_string(), body, "Delete")
        }
        Confirm::DeleteBackup(path) => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("backup");
            (
                "Delete backup".to_string(),
                format!("Delete backup \"{name}\"?\n\nThis cannot be undone."),
                "Delete",
            )
        }
        Confirm::DeleteAllBackups => (
            "Delete all backups".to_string(),
            "Delete all database backups for this session?\n\nThis cannot be undone."
                .to_string(),
            "Delete all",
        ),
        Confirm::CutTail(index) => {
            let count = app.tail_size(*index);
            let backup_note = if app.backup_enabled {
                "A full backup is taken and the JSON file is verified."
            } else {
                "The JSON file is verified; no backup is created."
            };
            (
                "Export and delete from here".to_string(),
                format!(
                    "This will export and delete {count} chat messages from the selected message to the end of the session.\n\nMessages hidden by search are included. System and compaction records are kept. {backup_note}\n\nContinue?"
                ),
                "Continue",
            )
        }
        Confirm::DeleteMessage(_) => (
            "Delete message".to_string(),
            if app.backup_enabled {
                "Delete this message and its parts?\n\nA database backup is saved first.".to_string()
            } else {
                "Delete this message and its parts?\n\nNo backup will be created.".to_string()
            },
            "Delete",
        ),
        Confirm::RestartOpenCode => (
            "Restart OpenCode".to_string(),
            "OpenCode will close and reopen. Unsaved work inside OpenCode may be lost. This editor stays open."
                .to_string(),
            "Restart",
        ),
    };
    let mut run = false;
    let modal = egui::Modal::new(egui::Id::unique("confirm_action")).show(ctx, |ui| {
        let p = palette(ui.visuals().dark_mode);
        ui.set_width(380.);
        ui.label(RichText::new(title).size(15.).strong().color(p.text_main));
        ui.add_space(8.);
        ui.add(egui::Label::new(RichText::new(body).size(14.).color(p.text_main)).wrap());
        ui.add_space(16.);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if action_button(ui, label, true, ButtonKind::Danger).clicked() {
                run = true;
            }
            if secondary_button(ui, "Cancel", true) {
                app.confirm = None;
            }
        });
    });
    if modal.should_close() {
        app.confirm = None;
    }
    if !run {
        return;
    }
    app.confirm = None;
    match action {
        Confirm::DeleteSessions(ids) => {
            app.start_file(FileTask::Delete(ids), ctx);
        }
        Confirm::DeleteBackup(path) => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("backup")
                .to_string();
            match crate::db::delete_backup(&app.db_path, &path) {
                Ok(()) => {
                    if app.last_backup.as_deref() == Some(path.as_path()) {
                        app.last_backup = None;
                    }
                    app.set_status(format!("Deleted backup: {name}"));
                }
                Err(error) => app.set_error(format!("Could not delete backup: {error}")),
            }
        }
        Confirm::DeleteAllBackups => match crate::db::delete_all_backups(&app.db_path) {
            Ok(n) => {
                app.last_backup = None;
                app.set_status(format!("Deleted {n} backup(s)."));
            }
            Err(error) => app.set_error(format!("Could not delete backups: {error}")),
        },
        Confirm::CutTail(index) => {
            let count = app.tail_size(index);
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Export to a new JSON file and delete from session")
                .add_filter("JSON file", &["json"])
                .set_file_name(format!(
                    "last-{count}-messages-{}.json",
                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                ))
                .save_file()
            {
                app.start_file(FileTask::Cut(path, index), ctx);
            }
        }
        Confirm::DeleteMessage(id) => {
            app.start_file(FileTask::DeleteMessage(id), ctx);
        }
        Confirm::RestartOpenCode => match crate::process::restart_opencode() {
            Ok(()) => app.set_status("Restarting OpenCode…"),
            Err(error) => app.set_error(error),
        },
    }
}

fn model_label(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return "-".into();
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return raw.into();
    };
    let id = value["id"].as_str().unwrap_or(raw);
    let mut label = match value["providerID"].as_str() {
        Some(provider) if !provider.is_empty() => format!("{provider}/{id}"),
        _ => id.to_string(),
    };
    if let Some(variant) = value["variant"].as_str() {
        label.push_str(&format!(" ({variant})"));
    }
    label
}

fn details_modal(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.show_details {
        return;
    }
    let Some(session) = app.selected_summary().cloned() else {
        app.show_details = false;
        return;
    };
    let mut close = false;
    let mut rename = false;
    let modal = egui::Modal::new(egui::Id::unique("session_details")).show(ctx, |ui| {
        let p = palette(ui.visuals().dark_mode);
        ui.set_width(440.);
        ui.label(RichText::new("Session details").size(15.).strong().color(p.text_main));
        ui.add_space(8.);
        egui::Grid::new("session_details_grid")
            .num_columns(2)
            .spacing([12., 6.])
            .show(ui, |ui| {
                let mut fact = |label: &str, value: String| {
                    ui.label(RichText::new(label).size(12.).color(p.text_muted));
                    ui.label(RichText::new(value).size(12.5).color(p.text_main));
                    ui.end_row();
                };
                fact("ID", session.id.clone());
                fact("Directory", session.directory.clone());
                fact("Created", format_ms(session.created_ms));
                fact("Updated", format_ms(session.updated_ms));
                fact("Status", if session.busy { "Working" } else { "Idle" }.into());
                fact(
                    "Agent",
                    if session.agent.trim().is_empty() { "-".into() } else { session.agent.clone() },
                );
                fact("Model", model_label(&session.model));
                fact("Cost", format!("${:.4}", session.cost));
                fact(
                    "Tokens",
                    format!(
                        "{} in / {} out / {} reasoning",
                        session.tokens_input, session.tokens_output, session.tokens_reasoning
                    ),
                );
                if let Some(parent) = &session.parent_id {
                    fact("Parent ID", parent.clone());
                }
            });
        ui.add_space(10.);
        ui.label(RichText::new("Title").size(12.).color(p.text_muted));
        ui.add(egui::TextEdit::singleline(&mut app.title_buffer).desired_width(f32::INFINITY));
        if session.busy {
            ui.label(
                RichText::new("Session is working. Wait for the turn to finish before renaming.")
                    .size(11.5)
                    .color(p.amber),
            );
        }
        ui.add_space(10.);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let changed = app.title_buffer.trim() != session.title.trim();
            if action_button(
                ui,
                "Rename",
                changed && !session.busy && !app.is_saving(),
                ButtonKind::Primary(84.),
            )
            .clicked()
            {
                rename = true;
            }
            if secondary_button(ui, "Close", true) {
                close = true;
            }
        });
    });
    if modal.should_close() {
        close = true;
    }
    if close {
        app.show_details = false;
    }
    if rename && app.rename_selected() {
        app.show_details = false;
    }
}

pub(crate) fn draw(app: &mut EditorApp, ui: &mut egui::Ui) {
    let p = palette(ui.visuals().dark_mode);
    let ctx = ui.ctx().clone();
    app.poll_file(&ctx);
    if app.file_busy() {
        guard_close(app, &ctx);
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(ui.available_height() * 0.4);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.heading(&app.status);
                ui.weak("Keep the editor open. Live sync will resume automatically.");
            });
        });
        return;
    }
    app.poll_save();
    app.poll_load(&ctx);
    app.poll_ai(&ctx);
    app.poll_sync();
    guard_close(app, &ctx);

    if app.conn.is_none() {
        egui::Panel::top("appearance").show(ui, |ui| theme_toggle(app, ui));
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(p.bg_soft).inner_margin(Margin::same(28)))
            .show(ui, |ui| {
                Frame::NONE
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(12)
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("OpenCode Session Editor")
                                .size(24.0)
                                .strong()
                                .color(p.text_main),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(
                                app.startup_error
                                    .as_deref()
                                    .unwrap_or("Could not open the database."),
                            )
                            .color(p.red),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("Database: {}", app.db_path.display()))
                                .small()
                                .color(p.text_muted),
                        );
                        ui.horizontal_wrapped(|ui| {
                            if primary_button(ui, "Choose database", true)
                                && let Some(path) = rfd::FileDialog::new()
                                    .set_title("Open an existing OpenCode database")
                                    .add_filter("SQLite database", &["db", "sqlite", "sqlite3"])
                                    .pick_file()
                            {
                                app.recover_database(path, &ctx);
                            }
                            if secondary_button(ui, "Retry", true) {
                                app.recover_database(app.db_path.clone(), &ctx);
                            }
                        });
                        ui.weak("The selected database is used for this run only.");
                    });
            });
        return;
    }

    let saving = app.is_saving() || app.loading();
    let can_reload = !saving && !app.has_unsaved_changes() && !app.ai.has_active_apply();
    let width = ui.available_width();
    let shortcuts =
        app.dialog.is_none() && app.confirm.is_none() && !app.confirm_close && !app.show_about;
    let command =
        |key| shortcuts && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key));
    if can_reload && command(egui::Key::K) {
        app.dialog = Some(Dialog::find());
    }
    let focus_search = command(egui::Key::F);
    let save_shortcut = command(egui::Key::S);
    let mut refresh_clicked = shortcuts
        && can_reload
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5));
    let mut delete_clicked = false;
    let mut about_clicked = false;
    let mut export_clicked = false;
    let mut import_clicked = false;
    let mut tail_export = false;
    let mut append = false;
    let mut markdown = false;
    let mut backup = false;
    let mut backup_toggle: Option<bool> = None;
    let mut restart_opencode = false;
    let mut backup_keep_change: Option<usize> = None;

    egui::Panel::top("topbar")
        .frame(
            Frame::NONE
                .fill(p.surface)
                .inner_margin(Margin::symmetric(18, 12))
                .stroke(Stroke::new(1.0, p.border_soft)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(icon) = &app.icon {
                    ui.image((icon.id(), egui::vec2(30., 30.)));
                }
                ui.label(
                    RichText::new(if width < 950. {
                        "Session Editor"
                    } else {
                        "OpenCode Session Editor"
                    })
                    .size(18.0)
                    .strong()
                    .color(p.text_main),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "About", true) {
                        about_clicked = true;
                    }
                    theme_toggle(app, ui);
                    if secondary_button(ui, "Refresh", can_reload) {
                        refresh_clicked = true;
                    }
                    if action_button(
                        ui,
                        if width < 950. { "Find" } else { "Search all" },
                        can_reload,
                        ButtonKind::Accent,
                    )
                    .on_hover_text("Search all sessions · Ctrl+K")
                    .clicked()
                    {
                        app.dialog = Some(Dialog::find());
                    }
                    if !app.ai.jobs.is_empty()
                        && secondary_button(ui, "AI queue", !saving && app.editing.is_none())
                    {
                        app.ai.visible = true;
                        app.ai.queue_visible = true;
                        if let Some(id) = app.selected_session.as_deref()
                            && app.ai.target_session.as_deref() != Some(id)
                        {
                            app.ai.load_targets(id, &app.messages);
                        }
                    }
                    let (label, fg, bg) = status_summary(p, app);
                    let pill_width = 22.0 + label.chars().count() as f32 * 7.0;
                    Frame::NONE
                        .fill(bg)
                        .corner_radius(14)
                        .inner_margin(Margin::symmetric(11, 4))
                        .show(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(pill_width, 20.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(8.0, 8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(rect.center(), 4.0, fg);
                                    ui.label(RichText::new(label).size(12.0).strong().color(fg));
                                },
                            );
                        });
                });
            });

            if let Some(error) = &app.sync_error {
                ui.colored_label(p.amber, format!("Live sync: {error}"));
            }
            if app.draft_conflict {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        p.amber,
                        "OpenCode changed or removed this text. Your draft is safe.",
                    );
                    if action_button(ui, "Review conflict", true, ButtonKind::Compact).clicked() {
                        app.dialog = Dialog::conflict(app);
                    }
                });
            }
            if !app.status.is_empty() && !app.status.starts_with("Ready.") && !saving {
                ui.add_space(4.0);
                let color = if app.status_is_error {
                    p.red
                } else {
                    p.text_muted
                };
                ui.add(egui::Label::new(RichText::new(&app.status).size(12.0).color(color)).wrap());
            }
        });

    if refresh_clicked {
        app.refresh();
        app.start_sync(&ctx);
    }
    if about_clicked {
        app.show_about = !app.show_about;
    }

    let mut clicked_session: Option<String> = None;
    let mut toggled_session: Option<String> = None;
    let mut delete_backup: Option<std::path::PathBuf> = None;
    let mut delete_all_backups = false;
    let inspecting = app.ai.visible || app.editing.is_some();
    if !inspecting || width >= 1100. {
        egui::Panel::left("sessions")
            .resizable(true)
            .default_size(282.0)
            .min_size(220.0)
            .max_size(if inspecting {
                width * 0.26
            } else {
                width * 0.42
            })
            .frame(
                Frame::NONE
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(12, 12))
                    .stroke(Stroke::new(1.0, p.border_soft)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if sidebar_tab(ui, "Sessions", !app.sidebar_backups, p).clicked() {
                        app.sidebar_backups = false;
                    }
                    if sidebar_tab(ui, "Backups", app.sidebar_backups, p).clicked() {
                        app.sidebar_backups = true;
                    }
                    if !app.sidebar_backups {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !app.session_selection.is_empty() {
                                let busy = app.any_selected_busy();
                                delete_clicked = action_button(
                                    ui,
                                    "Delete",
                                    can_reload && !busy,
                                    ButtonKind::Danger,
                                )
                                .on_hover_text(if busy {
                                    "Wait for the active turn to finish"
                                } else {
                                    "Delete selected sessions · Ctrl+click to select multiple"
                                })
                                .clicked();
                            }
                            ui.menu_button("Transfer", |ui| {
                                let can_export = app.selected_session.is_some() && can_reload;
                                ui.set_min_width(196.);
                                ui.strong("Whole session");
                                export_clicked = secondary_button(ui, "Export", can_export);
                                import_clicked = secondary_button(ui, "Import", can_reload);
                                markdown = secondary_button(ui, "Export Markdown", can_export);
                                ui.separator();
                                ui.strong("Chat messages");
                                ui.horizontal(|ui| {
                                    ui.label("Last");
                                    ui.add(
                                        egui::DragValue::new(&mut app.tail_count)
                                            .range(1..=1_000_000),
                                    );
                                });
                                tail_export =
                                    secondary_button(ui, "Export messages", can_export);
                                append = secondary_button(ui, "Append to end", can_export);
                                ui.separator();
                                backup = secondary_button(ui, "Back up database", can_reload);
                                restart_opencode =
                                    secondary_button(ui, "Restart OpenCode", can_reload);
                                if export_clicked
                                    || import_clicked
                                    || tail_export
                                    || append
                                    || markdown
                                    || backup
                                    || restart_opencode
                                {
                                    ui.close();
                                }
                            });
                        });
                    }
                });
                ui.add_space(4.);
                if app.sidebar_backups {
                    let backups = match crate::db::list_backups(&app.db_path) {
                        Ok(backups) => backups,
                        Err(error) => {
                            ui.colored_label(p.red, format!("Could not list backups: {error}"));
                            Vec::new()
                        }
                    };
                    let total: u64 = backups.iter().map(|b| b.size).sum();
                    ui.label(
                        RichText::new(format!(
                            "Backups: {} · {}",
                            backups.len(),
                            format_bytes(total)
                        ))
                        .size(12.)
                        .color(p.text_muted),
                    );
                    let mut enabled = app.backup_enabled;
                    if ui
                        .add_enabled(
                            !app.file_busy(),
                            egui::Checkbox::new(&mut enabled, "Automatic backups"),
                        )
                        .on_hover_text("Save a database backup before delete, import and cut")
                        .changed()
                    {
                        backup_toggle = Some(enabled);
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Keep last").size(11.5).color(p.text_muted));
                        let mut keep = app.backup_keep;
                        if ui
                            .add_enabled(
                                !app.file_busy(),
                                egui::DragValue::new(&mut keep).range(0..=100),
                            )
                            .on_hover_text("Older backups are removed automatically; 0 keeps all.")
                            .changed()
                        {
                            backup_keep_change = Some(keep);
                        }
                        ui.label(RichText::new("0 = all").size(11.).color(p.text_muted));
                    });
                    if !backups.is_empty()
                        && secondary_button(ui, "Delete all backups", !app.file_busy())
                    {
                        delete_all_backups = true;
                    }
                    if backups.is_empty() {
                        ui.add_space(8.);
                        ui.weak("No backups found.");
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for backup in &backups {
                                let hovered = ui.rect_contains_pointer(egui::Rect::from_min_size(
                                    ui.cursor().min,
                                    egui::vec2(ui.available_width(), 54.),
                                ));
                                Frame::NONE
                                    .fill(p.bg_soft)
                                    .corner_radius(8)
                                    .inner_margin(Margin::symmetric(9, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(
                                                    (ui.available_width() - 64.).max(60.),
                                                    40.,
                                                ),
                                                egui::Layout::top_down(egui::Align::LEFT),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&backup.name)
                                                                .size(11.5)
                                                                .strong()
                                                                .color(p.text_main),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(
                                                        backup.path.display().to_string(),
                                                    );
                                                    ui.label(
                                                        RichText::new(format_bytes(backup.size))
                                                            .size(11.)
                                                            .color(p.text_muted),
                                                    );
                                                },
                                            );
                                            if hovered {
                                                if action_button(
                                                    ui,
                                                    "Delete",
                                                    !app.file_busy(),
                                                    ButtonKind::Danger,
                                                )
                                                .on_hover_text("Delete this backup")
                                                .clicked()
                                                {
                                                    delete_backup = Some(backup.path.clone());
                                                }
                                            } else {
                                                ui.add_space(64.);
                                            }
                                        });
                                    });
                                ui.add_space(6.);
                            }
                        });
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                } else {
                    rounded_singleline(
                        ui,
                        &mut app.search,
                        "Search title, directory, or ID",
                        focus_search && app.selected_session.is_none(),
                    );
                    let filtered = app.session_indices();
                    let ctrl = ctx.input(|i| i.modifiers.command);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show_rows(ui, 62., filtered.len(), |ui, range| {
                            for &index in &filtered[range] {
                                let session = &app.sessions[index];
                                let selected = app
                                    .session_selection
                                    .iter()
                                    .any(|id| id == &session.id);
                                let title = if session.title.trim().is_empty() {
                                    "(untitled)"
                                } else {
                                    session.title.trim()
                                };
                                let card = Frame::NONE
                                    .fill(if selected {
                                        p.accent_soft
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::new(
                                        1.0,
                                        if selected {
                                            p.accent
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                    ))
                                    .corner_radius(8)
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 4.;
                                        ui.set_min_height(46.);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(title)
                                                    .size(13.5)
                                                    .strong()
                                                    .color(p.text_main),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_ui(|ui| {
                                            ui.label(format!(
                                                "{title}\n{}\n{}",
                                                session.directory, session.id
                                            ));
                                        });
                                        let (meta, meta_color) = if session.busy {
                                            (format!("Working · {}", format_ms(session.updated_ms)), p.amber)
                                        } else {
                                            (format_ms(session.updated_ms), p.text_muted)
                                        };
                                        ui.label(
                                            RichText::new(meta).size(11.0).color(meta_color),
                                        );
                                    });
                                let response = ui.interact(
                                    card.response.rect,
                                    ui.scope_id().with(("session_card", session.id.as_str())),
                                    egui::Sense::click(),
                                );
                                if response.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if response.hovered() || response.has_focus() {
                                    let pressed = response.is_pointer_button_down_on();
                                    ui.painter().rect(
                                        response.rect,
                                        8,
                                        p.accent
                                            .gamma_multiply(if pressed { 0.19 } else { 0.07 }),
                                        Stroke::new(if pressed { 1.5 } else { 1. }, p.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if response.clicked() {
                                    if ctrl {
                                        toggled_session = Some(session.id.clone());
                                    } else {
                                        clicked_session = Some(session.id.clone());
                                    }
                                }
                            }
                        });
                }
            });
    }
    if let Some(id) = clicked_session {
        app.open_session(&id, &ctx);
    }
    if let Some(id) = toggled_session {
        app.toggle_session_selection(&id, &ctx);
    }
    if let Some(keep) = backup_keep_change {
        app.set_backup_keep(keep);
    }
    if let Some(enabled) = backup_toggle {
        app.set_backup_enabled(enabled);
    }
    if let Some(path) = delete_backup {
        app.confirm = Some(Confirm::DeleteBackup(path));
    }
    if delete_all_backups {
        app.confirm = Some(Confirm::DeleteAllBackups);
    }
    if delete_clicked && !app.session_selection.is_empty() {
        app.confirm = Some(Confirm::DeleteSessions(app.session_selection.clone()));
    }
    if restart_opencode {
        app.confirm = Some(Confirm::RestartOpenCode);
    }
    if backup {
        app.start_file(FileTask::Backup, &ctx);
    }
    if export_clicked || tail_export || markdown {
        if app.is_saving() {
            app.set_error("Saving is in progress; please wait.");
        } else if app.has_unsaved_changes() {
            app.warn_unsaved();
        } else {
            let default_name = if markdown {
                app.default_export_name().replace(".json", ".md")
            } else if tail_export {
                format!("last-{}-messages.json", app.tail_count)
            } else {
                app.default_export_name()
            };
            let dialog = rfd::FileDialog::new();
            let dialog = if markdown {
                dialog.add_filter("Markdown", &["md"])
            } else {
                dialog.add_filter("JSON file", &["json"])
            };
            if let Some(path) = dialog
                .set_title("Export to a new file")
                .set_file_name(default_name)
                .save_file()
            {
                let task = if markdown {
                    FileTask::Markdown(path)
                } else {
                    FileTask::Json(path, tail_export.then_some(app.tail_count))
                };
                app.start_file(task, &ctx);
            }
        }
    }
    if import_clicked || append {
        if app.is_saving() {
            app.set_error("Saving is in progress; please wait.");
        } else if app.has_unsaved_changes() {
            app.warn_unsaved();
        } else if let Some(path) = rfd::FileDialog::new()
            .set_title(if append {
                "Append messages to the selected session"
            } else {
                "Import as new session"
            })
            .add_filter("JSON file", &["json"])
            .pick_file()
        {
            app.start_file(FileTask::Import(path, append), &ctx);
        }
    }
    if app.file_busy() {
        return;
    }

    let saving = app.is_saving();
    let dirty = app
        .editing
        .as_ref()
        .is_some_and(|edit| edit.buffer != edit.original);
    let edit_tabs = build_edit_tabs(app);
    let mut save_clicked = false;
    let mut cancel_clicked = false;
    let mut switch_edit: Option<(TextTarget, String, String)> = None;

    if app.ai.visible || app.editing.is_some() {
        egui::Panel::right("editor")
            .resizable(true)
            .default_size(400.0)
            .min_size(330.0)
            .max_size((ui.available_width() - 350.).max(330.))
            .frame(
                Frame::NONE
                    .fill(p.bg_soft)
                    .inner_margin(Margin::symmetric(12, 12)),
            )
            .show(ui, |ui| {
                if app.ai.visible {
                    crate::ai_ui::draw_panel(
                        &mut app.ai,
                        ui,
                        &ctx,
                        saving,
                        app.selected_session.as_deref(),
                    );
                    return;
                }
                Frame::NONE
                    .fill(p.surface)
                    .stroke(Stroke::new(1., p.border_soft))
                    .corner_radius(10)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height((ui.available_height() - 4.0).max(200.0));

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Edit Text")
                                    .size(15.)
                                    .strong()
                                    .color(p.text_main),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if action_button(ui, "History", !saving, ButtonKind::Compact)
                                        .on_hover_text("Compare previous versions and load a draft")
                                        .clicked()
                                    {
                                        app.dialog = Dialog::history(app, &ctx);
                                    }
                                    if action_button(ui, "Copy", true, ButtonKind::Compact)
                                        .clicked()
                                        && let Some(edit) = &app.editing
                                    {
                                        ctx.copy_text(edit.buffer.clone());
                                        app.set_status("Editor text copied.");
                                    }
                                },
                            );
                        });
                        if let Some(edit) = app.editing.as_ref() {
                            ui.label(
                                RichText::new(format!(
                                    "{} — {}",
                                    edit.label,
                                    target_desc(&edit.target)
                                ))
                                .size(11.5)
                                .color(p.text_muted),
                            );
                        }
                        if edit_tabs.len() > 1 {
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                for tab in &edit_tabs {
                                    if action_button(
                                        ui,
                                        &tab.name,
                                        !dirty && !saving,
                                        ButtonKind::Tab(tab.active),
                                    )
                                    .clicked()
                                    {
                                        switch_edit = Some((
                                            tab.target.clone(),
                                            app.messages[tab.message].parts[tab.part].text.clone(),
                                            tab.label.clone(),
                                        ));
                                    }
                                }
                            });
                        }
                        ui.add_space(8.0);

                        let footer_height = 100.0;
                        let edit_height = (ui.available_height() - footer_height).max(78.0);
                        Frame::NONE
                            .fill(p.surface)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(8)
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .max_height(edit_height)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if let Some(edit) = app.editing.as_mut() {
                                            ui.add_enabled(
                                                !saving,
                                                egui::TextEdit::multiline(&mut edit.buffer)
                                                    .id(egui::Id::unique((
                                                        "draft",
                                                        app.edit_generation,
                                                    )))
                                                    .desired_width(f32::INFINITY)
                                                    .desired_rows(18)
                                                    .frame(Frame::NONE)
                                                    .font(egui::TextStyle::Body),
                                            );
                                        }
                                    });
                            });
                        ui.add_space(6.0);

                        let dirty = app.has_unsaved_changes();
                        let busy = app.selected_busy();
                        if saving {
                            ui.label(RichText::new("Saving...").size(12.0).color(p.amber));
                        } else if busy {
                            ui.label(
                                RichText::new("Session is working. Wait to save.")
                                    .size(12.0)
                                    .color(p.amber),
                            );
                        } else if dirty {
                            ui.label(RichText::new("Unsaved changes.").size(12.0).color(p.amber));
                        } else {
                            ui.label(
                                RichText::new("Showing the original content.")
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            let can_save = dirty && !saving && !app.draft_conflict && !busy;
                            if primary_button(ui, "Save", can_save) || (save_shortcut && can_save) {
                                save_clicked = true;
                            }
                            if secondary_button(ui, "Cancel", !saving) {
                                cancel_clicked = true;
                            }
                        });
                    });
            });
    }

    if save_clicked {
        app.start_save(chrono::Utc::now().timestamp_millis(), ctx.clone());
    }
    if cancel_clicked {
        app.cancel_edit();
    }
    if let Some((target, original, label)) = switch_edit {
        app.begin_edit(target, original, label);
    }

    let mut pending_edit: Option<(TextTarget, String, String)> = None;
    let mut pending_ai: Option<TextTarget> = None;
    let mut pending_cut = None;
    let mut pending_delete_message: Option<String> = None;
    let mut open_details = false;
    let mut open_link: Option<String> = None;
    let (parent_link, child_links) = app.session_links();
    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(p.bg_soft)
                .inner_margin(Margin::symmetric(14, 12)),
        )
        .show(ui, |ui| {
            if app.loading() {
                centered_message(ui, "Loading messages…");
                return;
            }
            if app.selected_session.is_none() {
                ui.add_space((ui.available_height() * 0.37 - 70.).max(12.));
                ui.vertical_centered(|ui| {
                    if let Some(icon) = &app.icon {
                        ui.image((icon.id(), egui::vec2(76., 76.)));
                    }
                    if let Some(session) = app.sessions.first() {
                        ui.label(
                            RichText::new("Continue where you left off")
                                .size(22.)
                                .strong(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&session.title).size(14.).color(p.text_muted),
                            )
                            .truncate(),
                        );
                        ui.add_space(8.);
                        if primary_button(ui, "Open latest session", true) {
                            let id = session.id.clone();
                            app.open_session(&id, &ctx);
                            ui.ctx().request_repaint();
                        }
                    } else {
                        ui.heading("No sessions yet");
                        ui.weak(
                            "Start a conversation in OpenCode or use Transfer to import a session.",
                        );
                    }
                });
                return;
            }
            let visible_count = app.filtered_indices().len();
            let total_count = app.messages.len();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Messages")
                        .size(15.0)
                        .strong()
                        .color(p.text_main),
                );
                ui.label(
                    RichText::new(format!("{visible_count} / {total_count}"))
                        .size(12.0)
                        .color(p.text_muted),
                );
                if action_button(ui, "Details", true, ButtonKind::Compact).clicked() {
                    open_details = true;
                }
                ui.add_space(4.0);
                let show_clear = !app.message_search.is_empty();
                let width = (ui.available_width() - if show_clear { 65. } else { 12. }).max(65.0);
                Frame::NONE
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border_soft))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(9, 6))
                    .show(ui, |ui| {
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut app.message_search)
                                .id(egui::Id::unique("message_search"))
                                .hint_text("Search text or ID · Ctrl+F")
                                .desired_width(width - 18.0)
                                .frame(Frame::NONE),
                        );
                        if focus_search {
                            field.request_focus();
                        }
                    });
                if show_clear && action_button(ui, "Clear", true, ButtonKind::Compact).clicked() {
                    app.message_search.clear();
                    app.pending_scroll_to_bottom = true;
                }
            });
            if parent_link.is_some() || !child_links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if let Some((id, title)) = &parent_link {
                        ui.label(RichText::new("Parent:").size(11.5).color(p.text_muted));
                        if action_button(ui, title, true, ButtonKind::Compact).clicked() {
                            open_link = Some(id.clone());
                        }
                    }
                    if !child_links.is_empty() {
                        ui.label(RichText::new("Subagents:").size(11.5).color(p.text_muted));
                        for (id, title) in &child_links {
                            if action_button(ui, title, true, ButtonKind::Compact).clicked() {
                                open_link = Some(id.clone());
                            }
                        }
                    }
                });
                ui.add_space(2.);
            }
            let filtered = app.filtered_indices();
            if !app.message_search.trim().is_empty() {
                let total = app.search_hits.len();
                let current = app.search_current;
                let mut nav = 0i32;
                if ctx.memory(|m| m.has_focus(egui::Id::unique("message_search"))) {
                    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                        nav = -1;
                    }
                    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                        nav = 1;
                    }
                }
                ui.horizontal(|ui| {
                    let label = if total == 0 {
                        "0 matches".to_string()
                    } else {
                        format!("{} / {} matches", current + 1, total)
                    };
                    ui.label(RichText::new(label).size(11.5).color(p.text_muted));
                    if action_button(ui, "Prev", total > 0, ButtonKind::Compact).clicked() {
                        nav = -1;
                    }
                    if action_button(ui, "Next", total > 0, ButtonKind::Compact).clicked() {
                        nav = 1;
                    }
                    ui.label(RichText::new("Up/Down arrows").size(11.0).color(p.text_muted));
                });
                if nav != 0 {
                    app.step_search(nav as isize);
                }
            }
            ui.add_space(6.0);
            if total_count == 0 {
                centered_message(ui, "No messages to show in this session.");
                return;
            }
            if filtered.is_empty() {
                centered_message(ui, "No messages match your search.");
                return;
            }
            let scroll_target = app.pending_scroll_message.take();
            let scroll_to_bottom = app.pending_scroll_to_bottom && scroll_target.is_none();
            egui::ScrollArea::vertical()
                .id_salt(("messages", app.message_scroll_generation))
                .stick_to_bottom(true)
                .animated(false)
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, view| {
                    // Measure only nearby cards. Reserve the last known height for the rest.
                    let mut correction = 0.;
                    let groups = app.groups.clone();
                    let tail_start = groups
                        .len()
                        .saturating_sub((view.height() / 70.).ceil() as usize + 6);
                    let first = if scroll_to_bottom {
                        tail_start
                    } else {
                        app.heights.first_visible(view.min.y - 300.)
                    };
                    if let Some(target) = &scroll_target {
                        if let Some((row, _)) = groups
                            .iter()
                            .enumerate()
                            .find(|&(_, &(i, len))| {
                                app.messages[i..i + len].iter().any(|m| &m.id == target)
                            })
                        {
                            let y = app.heights.offset(row);
                            let height = app.heights.rows.get(row).copied().unwrap_or(0.).max(60.);
                            ui.scroll_to_rect(
                                egui::Rect::from_min_size(
                                    ui.cursor().min + egui::vec2(0., y),
                                    egui::vec2(ui.available_width(), height),
                                ),
                                Some(egui::Align::Center),
                            );
                        }
                    }
                    let mut y = app.heights.offset(first);
                    ui.add_space(y);
                    for (row, &(i, len)) in groups.iter().enumerate().skip(first) {
                        if !scroll_to_bottom && y > view.max.y + 300. {
                            ui.add_space(
                                app.heights.offset(groups.len()) - app.heights.offset(row),
                            );
                            break;
                        }
                        let height = app.heights.rows[row];
                        let start = ui.cursor().top();
                        let msg = &app.messages[i];
                        let bounds = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(ui.available_width(), (height - 10.).max(0.)),
                        );
                        let hover = matches!(msg.role.as_str(), "user" | "assistant")
                            && ui.rect_contains_pointer(bounds);
                        let (cut, delete) = ui
                            .push_id(&msg.id, |ui| {
                                draw_message_card(
                                    ui,
                                    app,
                                    &app.messages[i..i + len],
                                    &mut pending_edit,
                                    &mut pending_ai,
                                    hover,
                                )
                            })
                            .inner;
                        if cut {
                            pending_cut = Some(i);
                        }
                        if let Some(id) = delete {
                            pending_delete_message = Some(id);
                        }
                        ui.add_space(10.0);
                        let measured = ui.cursor().top() - start;
                        if y + height <= view.min.y && !scroll_to_bottom {
                            correction += measured - height;
                        }
                        app.heights.update(row, measured);
                        y += measured;
                    }
                    if scroll_to_bottom {
                        ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                    } else if correction.abs() > 0.5 {
                        ui.scroll_with_delta(egui::vec2(0., -correction));
                        ui.ctx().request_discard("Anchor measured messages");
                    }
                });
            if scroll_to_bottom {
                ctx.request_discard("Open at measured bottom");
                app.pending_scroll_to_bottom = false;
            } else if scroll_target.is_some() {
                app.pending_scroll_to_bottom = false;
            }
        });
    if let Some(id) = open_link {
        app.open_session(&id, &ctx);
    }
    if open_details {
        app.title_buffer = app
            .selected_summary()
            .map(|s| s.title.clone())
            .unwrap_or_default();
        app.show_details = true;
    }
    if let Some((target, original, label)) = pending_edit {
        app.begin_edit(target, original, label);
        ctx.request_repaint();
    }
    if let Some(target) = pending_ai {
        app.open_ai_for(&target);
        ctx.request_repaint();
    }
    if let Some(index) = pending_cut {
        app.confirm = Some(Confirm::CutTail(index));
    }
    if let Some(id) = pending_delete_message {
        app.confirm = Some(Confirm::DeleteMessage(id));
    }

    details_modal(app, &ctx);
    confirm_action(app, &ctx);
    if !app.confirm_close && app.confirm.is_none() {
        crate::library::draw(app, &ctx);
    }
    if app.show_about {
        let mut open = app.show_about;
        let db_path = app.db_path.display().to_string();
        egui::Window::new("About")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&ctx, |ui| {
                ui.label(
                    RichText::new("OpenCode Session Editor")
                        .strong()
                        .size(16.0)
                        .color(p.text_main),
                );
                ui.label(format!("Version v{}", env!("CARGO_PKG_VERSION")));
                ui.label(format!("Graphics: {}", app.renderer));
                ui.label("Ctrl+K   Search all    ·    Ctrl+F   Find    ·    Ctrl+S   Save    ·    F5   Refresh");
                if let Some(path)=&app.last_backup{ui.label(format!("Last backup: {}",path.display()));}
                ui.add_space(6.0);
                ui.label(
                    "A local desktop app for reading OpenCode sessions and editing their text.",
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("Database: {db_path}"))
                        .small()
                        .color(p.text_muted),
                );
            });
        app.show_about = open;
    }
}

struct EditTab {
    target: TextTarget,
    message: usize,
    part: usize,
    label: String,
    name: String,
    active: bool,
}

fn build_edit_tabs(app: &EditorApp) -> Vec<EditTab> {
    let Some(edit) = app.editing.as_ref() else {
        return Vec::new();
    };
    let Some((message, msg)) = app.messages.iter().enumerate().find(|(_, message)| {
        app.is_target_in_message(&message.id) && message.id == message_id(&edit.target)
    }) else {
        return Vec::new();
    };
    let mut tabs = Vec::new();
    for (index, part) in msg.parts.iter().enumerate() {
        if !part.editable {
            continue;
        }
        let target = EditorApp::part_target(msg, part);
        let name = if msg.role == "user" {
            "Message".to_string()
        } else if msg.role == "compaction" {
            "Summary".to_string()
        } else if part.kind == "reasoning" {
            "Thinking".to_string()
        } else {
            "Response".to_string()
        };
        tabs.push(EditTab {
            active: target == edit.target,
            target,
            message,
            part: index,
            label: role_label(&msg.role).to_string(),
            name,
        });
    }
    tabs
}

fn message_id(target: &TextTarget) -> &str {
    match target {
        TextTarget::UserMessage { message_id } => message_id,
        TextTarget::AssistantPart { message_id, .. } => message_id,
        TextTarget::CompactionSummary { message_id } => message_id,
    }
}

fn draw_message_card(
    ui: &mut egui::Ui,
    app: &EditorApp,
    group: &[MessageItem],
    pending_edit: &mut Option<(TextTarget, String, String)>,
    pending_ai: &mut Option<TextTarget>,
    hover: bool,
) -> (bool, Option<String>) {
    let p = palette(ui.visuals().dark_mode);
    let mut cut = false;
    let mut delete = None;
    let msg = &group[0];
    let is_editing = group.iter().any(|m| app.is_target_in_message(&m.id));
    let last = group.last().unwrap();
    let grouped = msg.role == "assistant"
        && (group.len() > 1 || last.parts.iter().any(|p| p.kind == "reasoning"));
    let fill = if msg.role == "user" {
        p.accent_soft
    } else {
        p.surface
    };
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(
            if is_editing { 2.0 } else { 1.0 },
            if is_editing { p.accent } else { p.border_soft },
        ))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(role_label(&msg.role)).size(13.).strong().color(if msg.role=="user" {p.accent_text} else {p.text_main}));
                ui.label(
                    RichText::new(if hover && ui.available_width()<380. {String::new()} else {format_ms(msg.created_ms)})
                        .size(11.0)
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if hover {
                        let can = !app.is_saving()
                            && !app.has_unsaved_changes()
                            && !app.ai.has_active_apply()
                            && !app.selected_busy();
                        if action_button(ui, "Delete", can, ButtonKind::Danger)
                            .on_hover_text(if group.len() > 1 {
                                "Delete the main message of this card after taking a backup."
                            } else {
                                "Delete this message and its parts after taking a backup."
                            })
                            .clicked()
                        {
                            delete = Some(last.id.clone());
                        }
                        cut=action_button(ui,if group.len()>1 {"Export and delete from group start"}else{"Export and delete from here"},
                            can,ButtonKind::Danger)
                            .on_hover_text("Exports from this message through the last one. Finish unsaved edits first.")
                            .clicked();
                    } else if is_editing {
                        chip(ui, "Editing", p.accent_text, p.accent_soft, p.accent);
                    }
                });
            });
            ui.add_space(6.0);
            if grouped {
                let steps=group.len()-1+usize::from(last.parts.iter().any(|p|p.kind!="text"));
                egui::CollapsingHeader::new(RichText::new(format!("Thinking and steps · {steps}")).color(p.text_muted))
                    .id_salt("steps")
                    .default_open(!app.message_search.trim().is_empty())
                    .show(ui,|ui|{
                        for m in group {
                            draw_parts(ui, app, m, pending_edit, pending_ai, |kind| {
                                m.id != last.id || kind != "text"
                            });
                        }
                    });
            }
            draw_parts(ui, app, last, pending_edit, pending_ai, |kind| {
                !grouped || kind == "text"
            });
        });
    (cut, delete)
}

fn draw_searchable_text(
    ui: &mut egui::Ui,
    app: &EditorApp,
    text: &str,
    size: f32,
    color: Color32,
    p: &Palette,
) {
    let query = app.message_search.trim();
    let ranges = if query.is_empty() {
        Vec::new()
    } else {
        EditorApp::search_ranges(text, query)
    };
    if ranges.is_empty() {
        ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
        return;
    }
    let font = egui::FontId::proportional(size);
    let normal = egui::TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let hit = egui::TextFormat {
        font_id: font,
        color: p.text_main,
        background: p.amber_bg,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    let mut last = 0;
    for (start, end) in ranges {
        if start > last {
            job.append(&text[last..start], 0., normal.clone());
        }
        job.append(&text[start..end], 0., hit.clone());
        last = end;
    }
    if last < text.len() {
        job.append(&text[last..], 0., normal);
    }
    ui.add(egui::Label::new(job).wrap());
}

fn draw_parts(
    ui: &mut egui::Ui,
    app: &EditorApp,
    msg: &MessageItem,
    pending_edit: &mut Option<(TextTarget, String, String)>,
    pending_ai: &mut Option<TextTarget>,
    include: impl Fn(&str) -> bool,
) {
    let p = palette(ui.visuals().dark_mode);
    for (index, part) in msg.parts.iter().enumerate() {
        if !include(&part.kind) {
            continue;
        }
        ui.push_id((&msg.id, index), |ui| {
            if part.editable {
                draw_searchable_text(ui, app, &part.text, 15., p.text_main, p);
                ui.add_space(4.0);
                let target = EditorApp::part_target(msg, part);
                let is_current = app
                    .editing
                    .as_ref()
                    .is_some_and(|edit| edit.target == target);
                if is_current {
                    chip(ui, "Editing", p.accent_text, p.accent_soft, p.accent);
                } else {
                    let text = if msg.role == "user" {
                        "Edit"
                    } else if part.kind == "reasoning" {
                        "Edit thinking"
                    } else {
                        "Edit response"
                    };
                    let can_edit = !app.is_saving() && !app.ai.has_active_apply() && !app.has_unsaved_changes();
                    ui.horizontal_wrapped(|ui| {
                        if secondary_button(ui, text, can_edit) {
                            *pending_edit = Some((
                                target.clone(),
                                part.text.clone(),
                                role_label(&msg.role).to_string(),
                            ));
                        }
                        if action_button(ui,"Edit with OpenCode",can_edit,ButtonKind::Accent)
                            .on_hover_text(
                                "Rewrite this text with the selected model. You can select more than one text.",
                            )
                            .clicked()
                        {
                            *pending_ai = Some(target);
                        }
                    });
                }
            } else {
                let title = format!("{} (read-only)", read_only_label(&part.kind));
                egui::CollapsingHeader::new(RichText::new(title).size(11.5).color(p.text_muted))
                    .default_open(false)
                    .show(ui, |ui| {
                        if part.text.trim().is_empty() {
                            ui.label(RichText::new("(empty)").size(11.5).color(p.text_muted));
                        } else {
                            draw_searchable_text(ui, app, &part.text, 12., p.text_muted, p);
                        }
                    });
            }
        });
        if index + 1 < msg.parts.len() {
            ui.add_space(4.0);
        }
    }
}

fn read_only_label(kind: &str) -> String {
    match kind {
        "reasoning" => "Reasoning".to_string(),
        "tool" => "Tool".to_string(),
        "summary" => "Summary".to_string(),
        "idle" => "Status".to_string(),
        other => kind_label(other).to_string(),
    }
}

fn chip(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32, stroke: Color32) {
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(fg));
        });
}

fn rounded_singleline(ui: &mut egui::Ui, value: &mut String, hint: &str, focus: bool) {
    let p = palette(ui.visuals().dark_mode);
    Frame::NONE
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border_soft))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let field = ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY)
                    .frame(Frame::NONE),
            );
            if focus {
                field.request_focus();
            }
        });
}

fn centered_message(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui.visuals().dark_mode);
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        Frame::NONE
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border_soft))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.label(RichText::new(text).size(13.0).color(p.text_muted));
            });
    });
}

fn theme_toggle(app: &mut EditorApp, ui: &mut egui::Ui) {
    let dark = ui.visuals().dark_mode;
    if secondary_button(ui, if dark { "Light mode" } else { "Dark mode" }, true) {
        set_theme(ui.ctx(), !dark);
        if let Some(path) = app.theme_path.as_deref()
            && let Err(e) = save_dark(path, !dark)
        {
            app.set_error(format!("Could not save theme preference: {e}"));
        }
        ui.ctx().request_repaint();
    }
}

fn secondary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    action_button(ui, text, enabled, ButtonKind::Secondary).clicked()
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    action_button(ui, text, enabled, ButtonKind::Primary(96.)).clicked()
}

fn status_summary(p: &Palette, app: &EditorApp) -> (&'static str, Color32, Color32) {
    if app.loading() {
        return ("Loading", p.accent_text, p.accent_soft);
    }
    if app.status_is_error {
        return ("Error", p.red, p.red_bg);
    }
    if app.is_saving() {
        return ("Saving", p.amber, p.amber_bg);
    }
    if app.sync_error.is_some() {
        return ("Sync issue", p.amber, p.amber_bg);
    }
    if app.sync_ready {
        return ("Live", p.green, p.green_bg);
    }
    if app.status.starts_with("Saved") {
        return ("Saved", p.green, p.green_bg);
    }
    if app.status.starts_with("Imported") {
        return ("Imported", p.green, p.green_bg);
    }
    if app.status.starts_with("Exported") {
        return ("Exported", p.green, p.green_bg);
    }
    ("Ready", p.green, p.green_bg)
}

pub(crate) fn apply_theme(ctx: &egui::Context) {
    set_theme(ctx, false);
}

pub(crate) fn set_theme(ctx: &egui::Context, dark: bool) {
    let p = palette(dark);
    let mode = if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(mode);
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = p.bg_soft;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = p.surface;
    visuals.faint_bg_color = p.bg_soft;
    visuals.override_text_color = Some(p.text_main);
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1., p.border_soft);
    visuals.widgets.inactive.bg_fill = p.bg_soft;
    visuals.widgets.inactive.weak_bg_fill = p.bg_soft;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_main);
    visuals.widgets.hovered.bg_fill = p.accent_soft;
    visuals.widgets.hovered.weak_bg_fill = p.accent_soft;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_main);
    visuals.widgets.active.bg_fill = p.accent_soft.lerp_to_gamma(p.accent, 0.24);
    visuals.widgets.active.weak_bg_fill = visuals.widgets.active.bg_fill;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text_main);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(12);

    let mut style = (*ctx.style_of(mode)).clone();
    style.visuals = visuals;
    for (kind, size) in [
        (egui::TextStyle::Body, 14.),
        (egui::TextStyle::Button, 13.),
        (egui::TextStyle::Small, 12.),
        (egui::TextStyle::Heading, 18.),
    ] {
        style
            .text_styles
            .insert(kind, egui::FontId::proportional(size));
    }
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    ctx.set_style_of(mode, style);
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    #[test]
    fn sync_failure_is_not_hidden_by_a_previous_save() {
        let mut app = EditorApp::with_error("example.db".into(), String::new());
        app.set_status("Saved: User");
        app.sync_error = Some("Database busy".into());
        assert_eq!(status_summary(&LIGHT, &app).0, "Sync issue");
        app.sync_error = None;
        app.sync_ready = true;
        assert_eq!(status_summary(&LIGHT, &app).0, "Live");
    }
    #[test]
    fn buttons_show_hover_and_pressed_states_in_both_themes() {
        for dark in [false, true] {
            for primary in [true, false] {
                let ctx = egui::Context::default();
                set_theme(&ctx, dark);
                let mut time = 0.;
                let mut frame = |events, enabled| {
                    time += 0.2;
                    let mut clicked = false;
                    let mut out = ctx.run_ui(
                        egui::RawInput {
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            clicked = if primary {
                                primary_button(ui, "Action", enabled)
                            } else {
                                secondary_button(ui, "Action", enabled)
                            };
                        },
                    );
                    out.textures_delta.clear();
                    let rect = out
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Rect(r)
                                if r.fill != Color32::TRANSPARENT
                                    && r.rect.width() < 200.
                                    && r.rect.width() > 25. =>
                            {
                                Some((r.rect, r.fill))
                            }
                            _ => None,
                        })
                        .expect("button surface");
                    (rect, clicked, out.platform_output.cursor_icon)
                };
                let (idle, _, _) = frame(vec![], true);
                let pos = idle.0.center();
                let event = |pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Default::default(),
                };
                frame(vec![egui::Event::PointerMoved(pos)], true);
                let (hover, _, cursor) = frame(vec![], true);
                let (press, clicked, _) = frame(vec![event(true)], true);
                assert_ne!(idle.1, hover.1);
                assert_ne!(hover.1, press.1);
                assert_eq!(cursor, egui::CursorIcon::PointingHand);
                assert!(!clicked);
                assert!(frame(vec![event(false)], true).1);
                frame(vec![event(true)], true);
                let outside = pos + egui::vec2(0., 90.);
                assert!(
                    !frame(
                        vec![
                            egui::Event::PointerMoved(outside),
                            egui::Event::PointerButton {
                                pos: outside,
                                pressed: false,
                                button: egui::PointerButton::Primary,
                                modifiers: Default::default()
                            }
                        ],
                        true
                    )
                    .1
                );
                frame(vec![egui::Event::PointerMoved(pos)], false);
                let (disabled, _, _) = frame(vec![], false);
                assert_eq!(frame(vec![event(true)], false).0, disabled);
                assert!(!frame(vec![event(false)], false).1);
            }
        }
    }
}
