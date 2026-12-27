use crate::app::{EditorApp, format_ms, kind_label, role_label, target_desc};
use crate::db::filter_sessions;
use crate::model::{MessageItem, TextTarget};
use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke};

const BG_APP: Color32 = Color32::from_rgb(235, 241, 247);
const BG_SESSIONS: Color32 = Color32::from_rgb(223, 236, 247);
const BG_WHITE: Color32 = Color32::from_rgb(255, 255, 255);
const BG_SOFT: Color32 = Color32::from_rgb(246, 249, 252);
const BG_USER_CARD: Color32 = Color32::from_rgb(233, 243, 252);
const BG_ASSISTANT_CARD: Color32 = Color32::from_rgb(255, 255, 255);
const BG_OTHER_CARD: Color32 = Color32::from_rgb(246, 244, 238);
const BORDER: Color32 = Color32::from_rgb(204, 216, 228);
const BORDER_SOFT: Color32 = Color32::from_rgb(223, 231, 239);
const TEXT_MAIN: Color32 = Color32::from_rgb(28, 43, 58);
const TEXT_MUTED: Color32 = Color32::from_rgb(100, 120, 139);
const ACCENT: Color32 = Color32::from_rgb(54, 141, 161);
const ACCENT_DARK: Color32 = Color32::from_rgb(30, 66, 82);
const ACCENT_SOFT: Color32 = Color32::from_rgb(208, 232, 241);
const PURPLE_BG: Color32 = Color32::from_rgb(238, 232, 250);
const PURPLE_TEXT: Color32 = Color32::from_rgb(100, 76, 158);
const GREEN: Color32 = Color32::from_rgb(42, 135, 84);
const GREEN_BG: Color32 = Color32::from_rgb(231, 245, 236);
const RED: Color32 = Color32::from_rgb(190, 65, 65);
const RED_BG: Color32 = Color32::from_rgb(252, 236, 236);
const AMBER: Color32 = Color32::from_rgb(160, 102, 22);
const AMBER_BG: Color32 = Color32::from_rgb(253, 244, 226);

pub(crate) fn draw(app: &mut EditorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    apply_theme(&ctx);
    app.poll_save(&ctx);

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
                                    .unwrap_or("Veritabanı açılamadı."),
                            )
                            .color(RED),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("Veritabanı: {}", app.db_path.display()))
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

    egui::Panel::top("topbar")
        .frame(
            Frame::NONE
                .fill(BG_WHITE)
                .inner_margin(Margin::symmetric(18, 12))
                .stroke(Stroke::new(1.0, BORDER_SOFT)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("OpenCode Session Editor")
                        .size(24.0)
                        .strong()
                        .color(TEXT_MAIN),
                );
                ui.label(
                    RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "Hakkında", true) {
                        about_clicked = true;
                    }
                    if secondary_button(ui, "Yenile", true) {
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
            ui.add_space(8.0);

            Frame::NONE
                .fill(BG_SOFT)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Veritabanı").size(11.0).color(TEXT_MUTED));
                    ui.add_space(2.0);
                    let path_width = ui.available_width();
                    Frame::NONE
                        .fill(BG_WHITE)
                        .stroke(Stroke::new(1.0, BORDER_SOFT))
                        .corner_radius(7)
                        .inner_margin(Margin::symmetric(9, 6))
                        .show(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2((path_width - 20.0).max(120.0), 18.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(app.db_path.display().to_string())
                                                .monospace()
                                                .size(12.0)
                                                .color(TEXT_MAIN),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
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
            let filtered: Vec<_> = filter_sessions(&app.sessions, &app.search)
                .into_iter()
                .cloned()
                .collect();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Oturumlar")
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
            rounded_singleline(ui, &mut app.search, "Başlık · ID ara");
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                let can_export = app.selected_session.is_some() && !saving;
                if secondary_button(ui, "Dışa Aktar...", can_export) {
                    export_clicked = true;
                }
                if secondary_button(ui, "İçe Aktar...", !saving) {
                    import_clicked = true;
                }
            });
            ui.add(
                egui::Label::new(
                    RichText::new("Seçili oturumu JSON'a aktar / dosyadan yeni oturum ekle")
                        .size(10.5)
                        .color(TEXT_MUTED),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for session in &filtered {
                        let selected = app.selected_session.as_deref() == Some(session.id.as_str());
                        let title = if session.title.trim().is_empty() {
                            "(başlıksız)"
                        } else {
                            session.title.trim()
                        };
                        let card = Frame::NONE
                            .fill(if selected {
                                BG_WHITE
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(Stroke::new(
                                if selected { 1.5 } else { 1.0 },
                                if selected {
                                    ACCENT
                                } else {
                                    Color32::TRANSPARENT
                                },
                            ))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(10, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title).size(13.5).strong().color(TEXT_MAIN),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(format_ms(session.updated_ms))
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&session.id)
                                            .monospace()
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                    )
                                    .truncate(),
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
                        ui.add_space(6.0);
                    }
                });
        });
    if let Some(id) = clicked_session {
        app.select_session(&id);
    }
    if export_clicked {
        if app.is_saving() {
            app.set_error("Kaydetme sürüyor; lütfen bekleyin.");
        } else if app.has_unsaved_changes() {
            app.warn_unsaved();
        } else {
            let default_name = app.default_export_name();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON dosyası", &["json"])
                .set_file_name(default_name)
                .save_file()
            {
                app.export_selected_to(&path);
            }
        }
    }
    if import_clicked {
        if app.is_saving() {
            app.set_error("Kaydetme sürüyor; lütfen bekleyin.");
        } else if app.has_unsaved_changes() {
            app.warn_unsaved();
        } else if let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON dosyası", &["json"])
            .pick_file()
        {
            app.import_from_path(&path);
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
        .default_size(430.0)
        .min_size(320.0)
        .frame(
            Frame::NONE
                .fill(BG_APP)
                .inner_margin(Margin::symmetric(12, 12)),
        )
        .show(ui, |ui| {
            let editing = app.editing.is_some();
            Frame::NONE
                .fill(BG_WHITE)
                .stroke(Stroke::new(
                    1.5,
                    if editing { ACCENT } else { BORDER },
                ))
                .corner_radius(10)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height((ui.available_height() - 4.0).max(200.0));
                    if !editing {
                        ui.label(
                            RichText::new("Metin Düzenleme")
                                .size(15.0)
                                .strong()
                                .color(TEXT_MAIN),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(
                                "Düzenlemek için ortadaki bir mesajın altındaki Düzenle düğmesine basın. \
                                 Değişiklikler yalnızca Kaydet'e bastığınızda veritabanına yazılır.",
                            )
                            .size(12.5)
                            .color(TEXT_MUTED),
                        );
                        return;
                    }

                    ui.label(
                        RichText::new("Metin Düzenleme")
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
                                        "Orijinal içerik, siz kaydedene kadar korunur. \
                                         Kaydet'e bastığınızda metin veritabanına yazılır.",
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
                        ui.label(
                            RichText::new("Kaydediliyor...")
                                .size(12.0)
                                .color(AMBER),
                        );
                    } else if dirty {
                        ui.label(
                            RichText::new("Kaydedilmemiş değişiklik var.")
                                .size(12.0)
                                .color(AMBER),
                        );
                    } else {
                        ui.label(
                            RichText::new("Orijinal içeriği gösteriyorsunuz.")
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Kaydet", dirty && !saving) {
                            save_clicked = true;
                        }
                        if secondary_button(ui, "İptal", !saving) {
                            cancel_clicked = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Her kayıtta önce hafif geri alma kaydı alınır.")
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
    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(BG_APP)
                .inner_margin(Margin::symmetric(14, 12)),
        )
        .show(ui, |ui| {
            if app.selected_session.is_none() {
                centered_message(ui, "Soldan bir oturum seçin.");
                return;
            }
            let visible_count = app.filtered_messages().len();
            let total_count = app.messages.len();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Mesajlar")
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
                                .hint_text("Metin · ID ara")
                                .desired_width(width - 18.0)
                                .frame(Frame::NONE),
                        );
                    });
            });
            ui.add_space(6.0);
            if total_count == 0 {
                centered_message(ui, "Bu oturumda gösterilecek mesaj yok.");
                return;
            }
            let filtered = app.filtered_messages();
            if filtered.is_empty() {
                centered_message(ui, "Aramayla eşleşen mesaj yok.");
                return;
            }
            let scroll_to_bottom = app.pending_scroll_to_bottom;
            egui::ScrollArea::vertical()
                .id_salt(("messages", app.message_scroll_generation))
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for msg in filtered {
                        draw_message_card(ui, app, msg, &mut pending_edit);
                        ui.add_space(10.0);
                    }
                    if scroll_to_bottom {
                        ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                    }
                });
            if scroll_to_bottom {
                app.pending_scroll_to_bottom = false;
            }
        });
    if let Some((target, original, label)) = pending_edit {
        app.begin_edit(target, original, label);
    }

    if app.show_about {
        let mut open = app.show_about;
        let db_path = app.db_path.display().to_string();
        egui::Window::new("Hakkında")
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
                ui.label(format!("Sürüm v{}", env!("CARGO_PKG_VERSION")));
                ui.add_space(6.0);
                ui.label("OpenCode oturumlarını okumak ve metinlerini düzenlemek için yerel masaüstü uygulaması.");
                ui.add_space(6.0);
                ui.label(RichText::new(format!("Veritabanı: {db_path}")).small().color(TEXT_MUTED));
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
            "Mesaj".to_string()
        } else if msg.role == "compaction" {
            "Özet".to_string()
        } else if part.kind == "reasoning" {
            "Thinking".to_string()
        } else {
            "Cevap".to_string()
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
    msg: &MessageItem,
    pending_edit: &mut Option<(TextTarget, String, String)>,
) {
    let is_editing = app.is_target_in_message(&msg.id);
    let has_thinking = msg.parts.iter().any(|part| part.kind == "reasoning");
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
                    if is_editing {
                        chip(ui, "Düzenleniyor", ACCENT_DARK, ACCENT_SOFT, ACCENT);
                    }
                    if has_thinking {
                        chip(ui, "Thinking", PURPLE_TEXT, PURPLE_BG, PURPLE_BG);
                    }
                });
            });
            ui.add_space(6.0);
            for (index, part) in msg.parts.iter().enumerate() {
                ui.push_id((&msg.id, index), |ui| {
                    if part.editable {
                        ui.add(
                            egui::Label::new(RichText::new(&part.text).size(13.5).color(TEXT_MAIN))
                                .wrap(),
                        );
                        ui.add_space(4.0);
                        let target = EditorApp::part_target(msg, part);
                        let is_current = app
                            .editing
                            .as_ref()
                            .is_some_and(|edit| edit.target == target);
                        if is_current {
                            chip(ui, "Düzenleniyor", ACCENT_DARK, ACCENT_SOFT, ACCENT);
                        } else {
                            let text = if msg.role == "user" {
                                "Düzenle"
                            } else if part.kind == "reasoning" {
                                "Thinking'i düzenle"
                            } else {
                                "Cevabı düzenle"
                            };
                            if secondary_button(ui, text, !app.is_saving()) {
                                *pending_edit = Some((
                                    target,
                                    part.text.clone(),
                                    role_label(&msg.role).to_string(),
                                ));
                            }
                        }
                    } else {
                        let title = format!("{} (salt okunur)", read_only_label(&part.kind));
                        egui::CollapsingHeader::new(
                            RichText::new(title).size(11.5).color(TEXT_MUTED),
                        )
                        .default_open(false)
                        .show(ui, |ui| {
                            if part.text.trim().is_empty() {
                                ui.label(RichText::new("(boş)").size(11.5).color(TEXT_MUTED));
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
        });
}

fn read_only_label(kind: &str) -> String {
    match kind {
        "reasoning" => "Akıl yürütme".to_string(),
        "tool" => "Araç".to_string(),
        "summary" => "Özet".to_string(),
        "idle" => "Durum".to_string(),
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
        return ("Hata", RED, RED_BG);
    }
    if app.is_saving() {
        return ("Kaydediliyor", AMBER, AMBER_BG);
    }
    if app.status.starts_with("Kaydedildi") {
        return ("Kaydedildi", GREEN, GREEN_BG);
    }
    if app.status.starts_with("İçe aktarıldı") {
        return ("İçe aktarıldı", GREEN, GREEN_BG);
    }
    if app.status.starts_with("Dışa aktarıldı") {
        return ("Dışa aktarıldı", GREEN, GREEN_BG);
    }
    ("Hazır", GREEN, GREEN_BG)
}

fn apply_theme(ctx: &egui::Context) {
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
