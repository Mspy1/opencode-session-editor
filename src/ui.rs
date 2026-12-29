use crate::app::{EditorApp, format_ms, kind_label, role_label, target_desc};
use crate::db::filter_sessions;
use crate::model::{MessageItem, TextTarget};
use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke};

const BG_APP: Color32 = Color32::from_rgb(244, 246, 251);
const BG_SESSIONS: Color32 = Color32::from_rgb(251, 252, 255);
const BG_WHITE: Color32 = Color32::from_rgb(255, 255, 255);
const BG_SOFT: Color32 = Color32::from_rgb(246, 249, 252);
const BG_USER_CARD: Color32 = Color32::from_rgb(235, 240, 255);
const BG_ASSISTANT_CARD: Color32 = Color32::from_rgb(255, 255, 255);
const BG_OTHER_CARD: Color32 = Color32::from_rgb(246, 244, 238);
const BORDER: Color32 = Color32::from_rgb(204, 216, 228);
const BORDER_SOFT: Color32 = Color32::from_rgb(223, 231, 239);
const TEXT_MAIN: Color32 = Color32::from_rgb(28, 43, 58);
const TEXT_MUTED: Color32 = Color32::from_rgb(100, 120, 139);
const ACCENT: Color32 = Color32::from_rgb(88, 102, 218);
const ACCENT_DARK: Color32 = Color32::from_rgb(61, 73, 181);
const ACCENT_SOFT: Color32 = Color32::from_rgb(226, 232, 255);
const PURPLE_TEXT: Color32 = Color32::from_rgb(100, 76, 158);
const GREEN: Color32 = Color32::from_rgb(42, 135, 84);
const GREEN_BG: Color32 = Color32::from_rgb(231, 245, 236);
const RED: Color32 = Color32::from_rgb(190, 65, 65);
const RED_BG: Color32 = Color32::from_rgb(252, 236, 236);
const AMBER: Color32 = Color32::from_rgb(160, 102, 22);
const AMBER_BG: Color32 = Color32::from_rgb(253, 244, 226);

pub(crate) fn draw(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    app.poll_save(&ctx);
    app.poll_ai(&ctx);

    if app.conn.is_none() {
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(BG_APP).inner_margin(Margin::same(28)))
            .show(ui, |ui| {
                Frame::NONE
                    .fill(BG_WHITE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(12)
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("OpenCode Session Editor")
                                .size(24.0)
                                .strong()
                                .color(TEXT_MAIN),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(
                                app.startup_error
                                    .as_deref()
                                    .unwrap_or("Could not open the database."),
                            )
                            .color(RED),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("Database: {}", app.db_path.display()))
                                .small()
                                .color(TEXT_MUTED),
                        );
                    });
            });
        return;
    }

    let saving = app.is_saving();
    let mut refresh_clicked = false;
    let mut about_clicked = false;
    let mut export_clicked = false;
    let mut import_clicked = false;
    let mut tail_export = false;
    let mut append = false;

    egui::Panel::top("topbar")
        .frame(
            Frame::NONE
                .fill(BG_WHITE)
                .inner_margin(Margin::symmetric(18, 12))
                .stroke(Stroke::new(1.0, BORDER_SOFT)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                chip(ui, "OC", BG_WHITE, ACCENT_DARK, ACCENT_DARK);
                ui.label(
                    RichText::new("OpenCode Session Editor")
                        .size(20.0)
                        .strong()
                        .color(TEXT_MAIN),
                );
                ui.label(
                    RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "About", true) {
                        about_clicked = true;
                    }
                    if secondary_button(ui, "Refresh", true) {
                        refresh_clicked = true;
                    }
                    let (label, fg, bg) = status_summary(app);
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

            if !app.status.is_empty() {
                ui.add_space(4.0);
                let color = if app.status_is_error { RED } else { TEXT_MUTED };
                ui.add(egui::Label::new(RichText::new(&app.status).size(12.0).color(color)).wrap());
            }
        });

    if refresh_clicked {
        app.refresh();
    }
    if about_clicked {
        app.show_about = !app.show_about;
    }

    let mut clicked_session: Option<String> = None;
    egui::Panel::left("sessions")
        .resizable(true)
        .default_size(330.0)
        .min_size(260.0)
        .frame(
            Frame::NONE
                .fill(BG_SESSIONS)
                .inner_margin(Margin::symmetric(12, 12))
                .stroke(Stroke::new(1.0, BORDER_SOFT)),
        )
        .show(ui, |ui| {
            let filtered = filter_sessions(&app.sessions, &app.search);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Sessions")
                        .size(15.0)
                        .strong()
                        .color(TEXT_MAIN),
                );
                ui.label(
                    RichText::new(filtered.len().to_string())
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });
            let can_export = app.selected_session.is_some() && !saving;
            ui.horizontal(|ui| {
                if secondary_button(ui, "Export", can_export) {
                    export_clicked = true;
                }
                if secondary_button(ui, "Import", !saving) {
                    import_clicked = true;
                }
            });
            ui.label(
                RichText::new("Message transfer")
                    .size(12.)
                    .strong()
                    .color(ACCENT_DARK),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("Last");
                ui.add(egui::DragValue::new(&mut app.tail_count).range(1..=1_000_000));
                if primary_button(ui, "Export messages", can_export) {
                    tail_export = true;
                }
                if secondary_button(ui, "Append to end", can_export) {
                    append = true;
                }
            });
            ui.label(
                RichText::new(
                    "Append to end adds the messages in the file to the selected session.",
                )
                .size(11.)
                .color(TEXT_MUTED),
            );
            ui.separator();
            rounded_singleline(ui, &mut app.search, "Search title, directory, or ID");
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, 62., filtered.len(), |ui, range| {
                    for session in &filtered[range] {
                        let selected = app.selected_session.as_deref() == Some(session.id.as_str());
                        let title = if session.title.trim().is_empty() {
                            "(untitled)"
                        } else {
                            session.title.trim()
                        };
                        let card = Frame::NONE
                            .fill(if selected {
                                ACCENT_SOFT
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if selected {
                                    ACCENT
                                } else {
                                    Color32::TRANSPARENT
                                },
                            ))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title).size(13.5).strong().color(TEXT_MAIN),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(format!(
                                    "{title}\n{}\n{}",
                                    session.directory, session.id
                                ));
                                ui.set_min_height(46.);
                                ui.label(
                                    RichText::new(format_ms(session.updated_ms))
                                        .size(11.0)
                                        .color(TEXT_MUTED),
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
                        if response.clicked() {
                            clicked_session = Some(session.id.clone());
                        }
                    }
                });
        });
    if let Some(id) = clicked_session {
        app.select_session(&id);
    }
    if export_clicked || tail_export {
        if app.is_saving() {
            app.set_error("Saving is in progress; please wait.");
        } else if app.has_unsaved_changes() {
            app.warn_unsaved();
        } else {
            let default_name = if tail_export {
                format!("last-{}-messages.json", app.tail_count)
            } else {
                app.default_export_name()
            };
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON file", &["json"])
                .set_file_name(default_name)
                .save_file()
            {
                if tail_export {
                    app.export_to(&path, Some(app.tail_count));
                } else {
                    app.export_selected_to(&path);
                }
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
            if append {
                app.import_file(&path, true);
            } else {
                app.import_from_path(&path);
            }
        }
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

    egui::Panel::right("editor")
        .resizable(true)
        .default_size(if app.ai.visible { 480.0 } else { 430.0 })
        .min_size(360.0)
        .frame(
            Frame::NONE
                .fill(BG_APP)
                .inner_margin(Margin::symmetric(12, 12)),
        )
        .show(ui, |ui| {
            if app.ai.visible {
                let session = app.selected_session.clone();
                crate::ai_ui::draw_panel(&mut app.ai, ui, &ctx, saving, session.as_deref());
                return;
            }
            let editing = app.editing.is_some();
            Frame::NONE
                .fill(BG_WHITE)
                .stroke(Stroke::new(1.5, if editing { ACCENT } else { BORDER }))
                .corner_radius(10)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height((ui.available_height() - 4.0).max(200.0));
                    if !editing {
                        ui.label(
                            RichText::new("Edit Text")
                                .size(15.0)
                                .strong()
                                .color(TEXT_MAIN),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(
                                "Click Edit below a message in the center pane to edit it. \
                                 Changes are written to the database only when you click Save.",
                            )
                            .size(12.5)
                            .color(TEXT_MUTED),
                        );
                        return;
                    }

                    ui.label(
                        RichText::new("Edit Text")
                            .size(15.0)
                            .strong()
                            .color(TEXT_MAIN),
                    );
                    if let Some(edit) = app.editing.as_ref() {
                        ui.label(
                            RichText::new(format!(
                                "{} — {}",
                                edit.label,
                                target_desc(&edit.target)
                            ))
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                    }
                    if edit_tabs.len() > 1 {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            for tab in &edit_tabs {
                                let active = tab.active;
                                let button = egui::Button::new(
                                    RichText::new(&tab.name)
                                        .size(12.0)
                                        .strong()
                                        .color(if active { ACCENT_DARK } else { TEXT_MUTED }),
                                )
                                .fill(if active {
                                    ACCENT_SOFT
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(if active {
                                    Stroke::new(1.0, ACCENT)
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(6)
                                .min_size(egui::vec2(72.0, 26.0));
                                if ui.add_enabled(!dirty && !saving, button).clicked() {
                                    switch_edit = Some((
                                        tab.target.clone(),
                                        tab.original.clone(),
                                        tab.label.clone(),
                                    ));
                                }
                            }
                        });
                    }
                    ui.add_space(8.0);

                    Frame::NONE
                        .fill(BG_SOFT)
                        .stroke(Stroke::new(1.0, BORDER_SOFT))
                        .corner_radius(8)
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "The original content is kept until you save. \
                                         Clicking Save writes the text to the database.",
                                    )
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        });
                    ui.add_space(8.0);

                    let footer_height = 92.0;
                    let edit_height = (ui.available_height() - footer_height).max(140.0);
                    Frame::NONE
                        .fill(BG_WHITE)
                        .stroke(Stroke::new(1.0, BORDER))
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
                                                .desired_width(f32::INFINITY)
                                                .desired_rows(18)
                                                .frame(Frame::NONE)
                                                .font(egui::TextStyle::Body),
                                        );
                                    }
                                });
                        });
                    ui.add_space(6.0);

                    if saving {
                        ui.label(RichText::new("Saving...").size(12.0).color(AMBER));
                    } else if dirty {
                        ui.label(RichText::new("Unsaved changes.").size(12.0).color(AMBER));
                    } else {
                        ui.label(
                            RichText::new("Showing the original content.")
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Save", dirty && !saving) {
                            save_clicked = true;
                        }
                        if secondary_button(ui, "Cancel", !saving) {
                            cancel_clicked = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("A lightweight undo record is written before each save.")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                });
        });

    if save_clicked {
        app.start_save(chrono::Utc::now().timestamp_millis());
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
    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(BG_APP)
                .inner_margin(Margin::symmetric(14, 12)),
        )
        .show(ui, |ui| {
            if app.selected_session.is_none() {
                centered_message(ui, "Select a session on the left.");
                return;
            }
            let filtered = app.filtered_indices();
            let visible_count = filtered.len();
            let total_count = app.messages.len();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Messages")
                        .size(15.0)
                        .strong()
                        .color(TEXT_MAIN),
                );
                ui.label(
                    RichText::new(format!("{visible_count} / {total_count}"))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
                ui.add_space(8.0);
                let width = (ui.available_width() - 12.0).max(120.0);
                Frame::NONE
                    .fill(BG_WHITE)
                    .stroke(Stroke::new(1.0, BORDER_SOFT))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(9, 6))
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.message_search)
                                .hint_text("Search text or ID")
                                .desired_width(width - 18.0)
                                .frame(Frame::NONE),
                        );
                    });
            });
            ui.add_space(6.0);
            if total_count == 0 {
                centered_message(ui, "No messages to show in this session.");
                return;
            }
            if filtered.is_empty() {
                centered_message(ui, "No messages match your search.");
                return;
            }
            let scroll_to_bottom = app.pending_scroll_to_bottom;
            app.heights.resize(total_count, 180.);
            egui::ScrollArea::vertical()
                .id_salt(("messages", app.message_scroll_generation))
                .stick_to_bottom(true)
                .animated(false)
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, view| {
                    // Measure only nearby cards. Reserve the last known height for the rest.
                    let mut y = 0.;
                    let mut skipped = 0.;
                    let mut correction = 0.;
                    let groups: Vec<_> = filtered
                        .chunk_by(|&a, &b| {
                            b == a + 1
                                && app.messages[a].role == "assistant"
                                && app.messages[b].role == "assistant"
                        })
                        .collect();
                    let tail_start = groups
                        .len()
                        .saturating_sub((view.height() / 70.).ceil() as usize + 6);
                    for (row, group) in groups.into_iter().enumerate() {
                        let i = group[0];
                        let height = app.heights[i];
                        let outside = if scroll_to_bottom {
                            row < tail_start
                        } else {
                            y + height < view.min.y - 300. || y > view.max.y + 300.
                        };
                        if outside {
                            skipped += height;
                            y += height;
                            continue;
                        }
                        ui.add_space(skipped);
                        skipped = 0.;
                        let start = ui.cursor().top();
                        let msg = &app.messages[i];
                        let bounds = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(ui.available_width(), (height - 10.).max(0.)),
                        );
                        let hover = matches!(msg.role.as_str(), "user" | "assistant")
                            && ui.rect_contains_pointer(bounds);
                        if ui
                            .push_id(&msg.id, |ui| {
                                draw_message_card(
                                    ui,
                                    app,
                                    &app.messages[i..i + group.len()],
                                    &mut pending_edit,
                                    &mut pending_ai,
                                    hover,
                                )
                            })
                            .inner
                        {
                            pending_cut = Some(i);
                        }
                        ui.add_space(10.0);
                        let measured = ui.cursor().top() - start;
                        if y + height <= view.min.y && !scroll_to_bottom {
                            correction += measured - height;
                        }
                        app.heights[i] = measured;
                        y += measured;
                    }
                    ui.add_space(skipped);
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
            }
        });
    if let Some((target, original, label)) = pending_edit {
        app.begin_edit(target, original, label);
        ctx.request_repaint();
    }
    if let Some(target) = pending_ai {
        app.open_ai_for(&target);
        ctx.request_repaint();
    }
    if let Some(index) = pending_cut {
        let count = app.tail_size(index);
        let confirmed=rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Export up to here and delete")
            .set_description(format!("This will export and delete {count} chat messages from the selected message to the end of the session.\n\nMessages hidden by search are included. System and compaction records are kept. A full backup is taken and the JSON file is verified.\n\nContinue?"))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if confirmed == rfd::MessageDialogResult::Yes
            && let Some(path) = rfd::FileDialog::new()
                .set_title("Export to a new JSON file and delete from session")
                .add_filter("JSON file", &["json"])
                .set_file_name(format!(
                    "last-{count}-messages-{}.json",
                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                ))
                .save_file()
        {
            app.cut_tail(index, &path);
        }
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
                        .color(TEXT_MAIN),
                );
                ui.label(format!("Version v{}", env!("CARGO_PKG_VERSION")));
                ui.add_space(6.0);
                ui.label(
                    "A local desktop app for reading OpenCode sessions and editing their text.",
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("Database: {db_path}"))
                        .small()
                        .color(TEXT_MUTED),
                );
            });
        app.show_about = open;
    }
}

struct EditTab {
    target: TextTarget,
    original: String,
    label: String,
    name: String,
    active: bool,
}

fn build_edit_tabs(app: &EditorApp) -> Vec<EditTab> {
    let Some(edit) = app.editing.as_ref() else {
        return Vec::new();
    };
    let Some(msg) = app.messages.iter().find(|message| {
        app.is_target_in_message(&message.id) && message.id == message_id(&edit.target)
    }) else {
        return Vec::new();
    };
    let mut tabs = Vec::new();
    for part in &msg.parts {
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
            original: part.text.clone(),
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
) -> bool {
    let mut cut = false;
    let msg = &group[0];
    let is_editing = group.iter().any(|m| app.is_target_in_message(&m.id));
    let last = group.last().unwrap();
    let grouped = msg.role == "assistant"
        && (group.len() > 1 || last.parts.iter().any(|p| p.kind == "reasoning"));
    let fill = match msg.role.as_str() {
        "user" => BG_USER_CARD,
        "assistant" => BG_ASSISTANT_CARD,
        _ => BG_OTHER_CARD,
    };
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(
            if is_editing { 2.0 } else { 1.0 },
            if is_editing { ACCENT } else { BORDER },
        ))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                role_pill(ui, role_label(&msg.role));
                ui.label(
                    RichText::new(format_ms(msg.created_ms))
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if hover {
                        cut=ui.add_enabled(!app.is_saving() && !app.has_unsaved_changes(),
                            egui::Button::new(RichText::new(if group.len()>1 {"Export from group and delete"}else{"Export up to here and delete"}).size(12.).color(Color32::from_rgb(166,44,42))))
                            .on_hover_text("Exports from this message through the last one. Finish unsaved edits first.")
                            .clicked();
                    } else if is_editing {
                        chip(ui, "Editing", ACCENT_DARK, ACCENT_SOFT, ACCENT);
                    }
                });
            });
            ui.add_space(6.0);
            if grouped {
                let steps=group.len()-1+usize::from(last.parts.iter().any(|p|p.kind!="text"));
                egui::CollapsingHeader::new(RichText::new(format!("Thinking and steps · {steps}")).color(PURPLE_TEXT).strong())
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
    cut
}

fn draw_parts(
    ui: &mut egui::Ui,
    app: &EditorApp,
    msg: &MessageItem,
    pending_edit: &mut Option<(TextTarget, String, String)>,
    pending_ai: &mut Option<TextTarget>,
    include: impl Fn(&str) -> bool,
) {
    for (index, part) in msg.parts.iter().enumerate() {
        if !include(&part.kind) {
            continue;
        }
        ui.push_id((&msg.id, index), |ui| {
            if part.editable {
                ui.add(
                    egui::Label::new(RichText::new(&part.text).size(13.5).color(TEXT_MAIN)).wrap(),
                );
                ui.add_space(4.0);
                let target = EditorApp::part_target(msg, part);
                let is_current = app
                    .editing
                    .as_ref()
                    .is_some_and(|edit| edit.target == target);
                if is_current {
                    chip(ui, "Editing", ACCENT_DARK, ACCENT_SOFT, ACCENT);
                } else {
                    let text = if msg.role == "user" {
                        "Edit"
                    } else if part.kind == "reasoning" {
                        "Edit thinking"
                    } else {
                        "Edit response"
                    };
                    let can_edit = !app.is_saving() && !app.ai.has_active_apply();
                    ui.horizontal(|ui| {
                        if secondary_button(ui, text, can_edit) {
                            *pending_edit = Some((
                                target.clone(),
                                part.text.clone(),
                                role_label(&msg.role).to_string(),
                            ));
                        }
                        if ui
                            .add_enabled(
                                can_edit,
                                egui::Button::new(
                                    RichText::new("Edit with OpenCode")
                                        .size(12.0)
                                        .color(ACCENT_DARK),
                                )
                                .fill(ACCENT_SOFT)
                                .stroke(Stroke::new(1.0, ACCENT))
                                .corner_radius(8)
                                .min_size(egui::vec2(0.0, 30.0)),
                            )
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
                egui::CollapsingHeader::new(RichText::new(title).size(11.5).color(TEXT_MUTED))
                    .default_open(false)
                    .show(ui, |ui| {
                        if part.text.trim().is_empty() {
                            ui.label(RichText::new("(empty)").size(11.5).color(TEXT_MUTED));
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&part.text).size(12.0).color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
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

fn role_pill(ui: &mut egui::Ui, text: &str) {
    Frame::NONE
        .fill(Color32::from_rgb(241, 246, 251))
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(ACCENT_DARK));
        });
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

fn rounded_singleline(ui: &mut egui::Ui, value: &mut String, hint: &str) {
    Frame::NONE
        .fill(BG_WHITE)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY)
                    .frame(Frame::NONE),
            );
        });
}

fn centered_message(ui: &mut egui::Ui, text: &str) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        Frame::NONE
            .fill(BG_WHITE)
            .stroke(Stroke::new(1.0, BORDER_SOFT))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.label(RichText::new(text).size(13.0).color(TEXT_MUTED));
            });
    });
}

fn secondary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let color = if enabled {
        TEXT_MAIN
    } else {
        Color32::from_rgb(160, 172, 184)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).size(12.5).color(color))
            .fill(BG_WHITE)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .min_size(egui::vec2(0.0, 30.0)),
    )
    .clicked()
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let fill = if enabled {
        ACCENT_DARK
    } else {
        Color32::from_rgb(176, 188, 198)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).size(12.5).strong().color(BG_WHITE))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(8)
            .min_size(egui::vec2(96.0, 32.0)),
    )
    .clicked()
}

fn status_summary(app: &EditorApp) -> (&'static str, Color32, Color32) {
    if app.status_is_error {
        return ("Error", RED, RED_BG);
    }
    if app.is_saving() {
        return ("Saving", AMBER, AMBER_BG);
    }
    if app.status.starts_with("Saved") {
        return ("Saved", GREEN, GREEN_BG);
    }
    if app.status.starts_with("Imported") {
        return ("Imported", GREEN, GREEN_BG);
    }
    if app.status.starts_with("Exported") {
        return ("Exported", GREEN, GREEN_BG);
    }
    ("Ready", GREEN, GREEN_BG)
}

pub(crate) fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Light);
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = BG_APP;
    visuals.window_fill = BG_WHITE;
    visuals.extreme_bg_color = BG_WHITE;
    visuals.faint_bg_color = BG_SOFT;
    visuals.override_text_color = Some(TEXT_MAIN);
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(248, 250, 252);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(248, 250, 252);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_MAIN);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(235, 243, 249);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(235, 243, 249);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_MAIN);
    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_MAIN);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.window_corner_radius = CornerRadius::same(10);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style_of(egui::Theme::Light)).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    ctx.set_style_of(egui::Theme::Light, style);
}
