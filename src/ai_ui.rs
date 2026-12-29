use crate::ai::{AiWorkspace, JobStage};
use eframe::egui::{self, Color32, Frame, Margin, RichText, Stroke};

const BG_WHITE: Color32 = Color32::from_rgb(255, 255, 255);
const BG_SOFT: Color32 = Color32::from_rgb(246, 249, 252);
const BORDER: Color32 = Color32::from_rgb(204, 216, 228);
const BORDER_SOFT: Color32 = Color32::from_rgb(223, 231, 239);
const TEXT_MAIN: Color32 = Color32::from_rgb(28, 43, 58);
const TEXT_MUTED: Color32 = Color32::from_rgb(100, 120, 139);
const ACCENT: Color32 = Color32::from_rgb(88, 102, 218);
const ACCENT_DARK: Color32 = Color32::from_rgb(61, 73, 181);
const ACCENT_SOFT: Color32 = Color32::from_rgb(235, 238, 255);
const PURPLE: Color32 = Color32::from_rgb(109, 70, 181);
const PURPLE_BG: Color32 = Color32::from_rgb(243, 238, 252);
const GREEN: Color32 = Color32::from_rgb(42, 135, 84);
const GREEN_BG: Color32 = Color32::from_rgb(231, 245, 236);
const RED: Color32 = Color32::from_rgb(184, 63, 63);
const RED_BG: Color32 = Color32::from_rgb(253, 237, 237);
const AMBER: Color32 = Color32::from_rgb(155, 98, 20);
const AMBER_BG: Color32 = Color32::from_rgb(254, 246, 228);

enum QueueAction {
    Apply(u64),
    Cancel(u64),
    Retry(u64),
    Remove(u64),
}

pub(crate) fn draw_panel(
    ai: &mut AiWorkspace,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    saving: bool,
    selected_session: Option<&str>,
) {
    ai.ensure_models(ctx);

    ui.horizontal(|ui| {
        badge(ui, "AI", ACCENT_DARK, ACCENT_SOFT, ACCENT);
        ui.label(
            RichText::new("Edit with OpenCode")
                .size(16.0)
                .strong()
                .color(TEXT_MAIN),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, "Close") {
                ai.visible = false;
            }
        });
    });
    ui.label(
        RichText::new("Rewrite the selected texts with the model you choose. Changes are validated and queued when OpenCode is busy.")
            .size(11.5)
            .color(TEXT_MUTED),
    );
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("ai_panel_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // ---- Model selection ----
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                section_title(ui, "1 · Model");
                if let Some(model) = ai.selected_model.as_ref() {
                    ui.label(RichText::new(format!("Selected: {}", model.name)).size(11.5).color(ACCENT_DARK));
                } else {
                    ui.label(RichText::new("Choose one of the chat models available in OpenCode.").size(11.5).color(TEXT_MUTED));
                }
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut ai.model_search)
                        .hint_text("Search models (provider or name)")
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE),
                );
                ui.add_space(4.0);
                if ai.models_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Loading models from OpenCode…").size(12.0).color(TEXT_MUTED));
                    });
                } else if let Some(error) = ai.models_error.clone() {
                    ui.label(RichText::new(error).size(11.5).color(RED));
                    if small_button(ui, "Try again") {
                        ai.refresh_models(ctx);
                    }
                } else {
                    let query = ai.model_search.trim().to_lowercase();
                    let selected_text = ai
                        .selected_model
                        .as_ref()
                        .map(|m| m.label())
                        .unwrap_or_else(|| "Select a model".to_string());
                    let mut chosen = None;
                    egui::ComboBox::from_id_salt("ai_model_combo")
                        .selected_text(RichText::new(truncate(&selected_text, 38)).color(TEXT_MAIN))
                        .width(ui.available_width())
                        .height(290.0)
                        .show_ui(ui, |ui| {
                            let mut shown = 0usize;
                            for model in ai.models.iter() {
                                let haystack = format!("{} {} {}", model.provider_id, model.model_id, model.name).to_lowercase();
                                if !query.is_empty() && !haystack.contains(&query) {
                                    continue;
                                }
                                shown += 1;
                                let selected = ai.selected_model.as_ref() == Some(model);
                                if ui.selectable_label(selected, model.label()).clicked() {
                                    chosen = Some(model.clone());
                                }
                                if shown >= 160 {
                                    ui.label(RichText::new("Type to narrow the list.").size(10.5).color(TEXT_MUTED));
                                    break;
                                }
                            }
                            if shown == 0 {
                                ui.label(RichText::new("No matching models.").size(12.0).color(TEXT_MUTED));
                            }
                        });
                    if let Some(model) = chosen {
                        ai.selected_model = Some(model);
                    }
                }
                if small_button(ui, "Refresh models") {
                    ai.refresh_models(ctx);
                }
            });

            // ---- Targets ----
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    section_title(ui, "2 · Texts to edit");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{} selected", ai.selected_count())).size(11.5).strong().color(ACCENT_DARK));
                    });
                });
                ui.horizontal(|ui| {
                    if small_button(ui, "Select all") {
                        ai.toggle_all_targets(true);
                    }
                    if small_button(ui, "Clear") {
                        ai.toggle_all_targets(false);
                    }
                    ui.label(RichText::new(format!("{} texts", ai.targets.len())).size(11.0).color(TEXT_MUTED));
                });
                ui.add_space(3.0);
                if ai.targets.is_empty() {
                    ui.label(RichText::new("No editable user/assistant text in this session.").size(12.0).color(TEXT_MUTED));
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("ai_targets_scroll")
                        .max_height(220.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for idx in 0..ai.targets.len() {
                                let key = ai.targets[idx].key.clone();
                                let label = ai.targets[idx].label.clone();
                                let preview = ai.targets[idx].preview();
                                let full = ai.targets[idx].original.clone();
                                let mut checked = ai.selected_targets.contains(&key);
                                let response = ui
                                    .push_id(("ai_target", &key), |ui| {
                                        Frame::NONE
                                            .fill(if checked { ACCENT_SOFT } else { Color32::TRANSPARENT })
                                            .stroke(Stroke::new(1.0, if checked { ACCENT } else { BORDER_SOFT }))
                                            .corner_radius(7)
                                            .inner_margin(Margin::symmetric(7, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    let response = ui.checkbox(&mut checked, "");
                                                    ui.vertical(|ui| {
                                                        ui.label(RichText::new(label).size(11.0).strong().color(if checked { ACCENT_DARK } else { TEXT_MUTED }));
                                                        ui.add(egui::Label::new(RichText::new(preview).size(11.5).color(TEXT_MAIN)).truncate());
                                                    });
                                                    response.on_hover_text(full).changed()
                                                })
                                                .inner
                                            })
                                            .inner
                                    })
                                    .inner;
                                if response {
                                    if checked {
                                        ai.selected_targets.insert(key);
                                    } else {
                                        ai.selected_targets.remove(&key);
                                    }
                                }
                            }
                        });
                }
            });

            // ---- Instruction ----
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                section_title(ui, "3 · Instruction");
                ui.add(
                    egui::TextEdit::multiline(&mut ai.instruction)
                        .hint_text("e.g. Make it shorter, clearer, and more professional. The instruction is applied directly, not added to the text.")
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE),
                );
                ui.add_space(4.0);
                ui.checkbox(&mut ai.auto_apply, "Apply automatically when ready");
                ui.label(
                    RichText::new(if ai.auto_apply {
                        "When the agent responds, changes are queued safely and applied. Conflicts are regenerated from the latest content."
                    } else {
                        "The agent only prepares suggestions; you review and apply the changes."
                    })
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                let chars = ai.selected_char_count();
                ui.label(RichText::new(format!("Selected text: {chars} characters")).size(11.0).color(if chars > 120_000 { RED } else { TEXT_MUTED }));
                let session_ok = selected_session.is_some() && selected_session == ai.target_session.as_deref();
                let can_enqueue = !saving && session_ok && ai.selected_model.is_some() && !ai.instruction.trim().is_empty() && ai.selected_count() > 0;
                if primary_button(ui, "Edit with OpenCode", can_enqueue) {
                    if let Some(session_id) = selected_session {
                        match ai.enqueue(session_id) {
                            Ok(id) => ai.try_message = format!("#{id} added to the queue."),
                            Err(error) => ai.try_message = error,
                        }
                    }
                }
                if !session_ok {
                    ui.label(RichText::new("The target session changed; select the session and mark the texts again.").size(11.0).color(AMBER));
                } else if saving {
                    ui.label(RichText::new("Saving is in progress; you can add a new job when it finishes.").size(11.0).color(AMBER));
                }
                if !ai.try_message.is_empty() {
                    ui.add_space(4.0);
                    let is_error = !ai.try_message.starts_with('#');
                    ui.label(RichText::new(&ai.try_message).size(11.5).color(if is_error { RED } else { GREEN }));
                }
            });

            // ---- Queue ----
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    section_title(ui, "4 · Queue");
                    let active = ai.jobs.iter().filter(|j| !j.is_finished()).count();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{} active · {} total", active, ai.jobs.len())).size(11.5).color(TEXT_MUTED));
                    });
                });
                ui.add_space(3.0);
                if ai.jobs.is_empty() {
                    ui.label(RichText::new("No jobs yet. Select texts above and enter an instruction.").size(12.0).color(TEXT_MUTED));
                } else {
                    let mut actions: Vec<QueueAction> = Vec::new();
                    for job in ai.jobs.iter().rev() {
                        Frame::NONE
                            .fill(BG_SOFT)
                            .stroke(Stroke::new(1.0, BORDER_SOFT))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(9, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("#{}", job.id)).size(11.5).strong().color(TEXT_MUTED));
                                    ui.label(RichText::new(truncate(&job.model.name, 28)).size(11.5).strong().color(TEXT_MAIN))
                                        .on_hover_text(job.model.label());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        stage_badge(ui, job);
                                    });
                                });
                                ui.label(RichText::new(format!("{} texts · {}", job.targets.len(), job.status())).size(11.5).color(TEXT_MAIN));
                                if let Some(notice) = job.notice.as_deref() {
                                    let color = match job.stage {
                                        JobStage::Conflict | JobStage::Failed(_) => RED,
                                        JobStage::Applied(_) => GREEN,
                                        _ => AMBER,
                                    };
                                    ui.label(RichText::new(notice).size(11.0).color(color));
                                }
                                if let JobStage::Failed(error) = &job.stage {
                                    ui.label(RichText::new(error).size(11.5).color(RED));
                                }
                                ui.horizontal(|ui| {
                                    match job.stage {
                                        JobStage::Ready => {
                                            if primary_button(ui, "Apply", true) {
                                                actions.push(QueueAction::Apply(job.id));
                                            }
                                            if small_button(ui, "Cancel") {
                                                actions.push(QueueAction::Cancel(job.id));
                                            }
                                        }
                                        JobStage::Queued | JobStage::WaitingApply => {
                                            if small_button(ui, "Cancel") {
                                                actions.push(QueueAction::Cancel(job.id));
                                            }
                                        }
                                        JobStage::Running => {
                                            if job.cancel_requested {
                                                ui.spinner();
                                                ui.label(RichText::new("Cancelling…").size(11.0).color(TEXT_MUTED));
                                            } else if small_button(ui, "Cancel") {
                                                actions.push(QueueAction::Cancel(job.id));
                                            }
                                        }
                                        JobStage::Applying => {
                                            ui.spinner();
                                            ui.label(RichText::new("Writing…").size(11.0).color(TEXT_MUTED));
                                        }
                                        JobStage::Failed(_) | JobStage::Conflict => {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Retry with selected model")
                                                            .size(11.5)
                                                            .color(TEXT_MAIN),
                                                    )
                                                    .fill(BG_WHITE)
                                                    .stroke(Stroke::new(1.0, BORDER))
                                                    .corner_radius(7)
                                                    .min_size(egui::vec2(0.0, 26.0)),
                                                )
                                                .on_hover_text("Runs the job again with the model selected in the Model box.")
                                                .clicked()
                                            {
                                                actions.push(QueueAction::Retry(job.id));
                                            }
                                            if small_button(ui, "Remove") {
                                                actions.push(QueueAction::Remove(job.id));
                                            }
                                        }
                                        JobStage::Applied(_) | JobStage::Cancelled => {
                                            if small_button(ui, "Remove") {
                                                actions.push(QueueAction::Remove(job.id));
                                            }
                                        }
                                    }
                                });
                                if !job.changes.is_empty() {
                                    let changed: Vec<_> = job.changes.iter().filter(|c| c.new_text != c.old_text).collect();
                                    let unchanged = job.changes.len() - changed.len();
                                    let title = if changed.is_empty() {
                                        "The model proposed no changes".to_string()
                                    } else {
                                        format!("View suggestion · {} change(s)", changed.len())
                                    };
                                    egui::CollapsingHeader::new(RichText::new(title).size(11.5).color(ACCENT_DARK))
                                        .id_salt(("ai_changes", job.id))
                                        .default_open(false)
                                        .show(ui, |ui| {
                                            egui::ScrollArea::vertical()
                                                .id_salt(("ai_changes_scroll", job.id))
                                                .max_height(280.0)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    for change in &changed {
                                                        let label = job
                                                            .targets
                                                            .iter()
                                                            .find(|t| t.key == change.key)
                                                            .map(|t| t.label.as_str())
                                                            .unwrap_or("Text");
                                                        let unchanged_chip = if unchanged > 0 {
                                                            format!("{unchanged} texts unchanged")
                                                        } else {
                                                            String::new()
                                                        };
                                                        let _ = &unchanged_chip;
                                                        ui.label(RichText::new(label).size(11.0).strong().color(TEXT_MUTED));
                                                        Frame::NONE
                                                            .fill(RED_BG)
                                                            .corner_radius(6)
                                                            .inner_margin(Margin::symmetric(7, 5))
                                                            .show(ui, |ui| {
                                                                ui.set_width(ui.available_width());
                                                                ui.label(RichText::new("Before").size(10.0).strong().color(RED));
                                                                ui.add(egui::Label::new(RichText::new(&change.old_text).size(11.5).color(TEXT_MAIN)).wrap());
                                                            });
                                                        ui.add_space(3.0);
                                                        Frame::NONE
                                                            .fill(GREEN_BG)
                                                            .corner_radius(6)
                                                            .inner_margin(Margin::symmetric(7, 5))
                                                            .show(ui, |ui| {
                                                                ui.set_width(ui.available_width());
                                                                ui.label(RichText::new("After").size(10.0).strong().color(GREEN));
                                                                ui.add(egui::Label::new(RichText::new(&change.new_text).size(11.5).color(TEXT_MAIN)).wrap());
                                                            });
                                                        ui.add_space(7.0);
                                                    }
                                                });
                                        });
                                }
                            });
                        ui.add_space(6.0);
                    }
                    for action in actions {
                        match action {
                            QueueAction::Apply(id) => ai.apply_now(id),
                            QueueAction::Cancel(id) => ai.cancel(id),
                            QueueAction::Retry(id) => ai.retry(id),
                            QueueAction::Remove(id) => ai.remove(id),
                        }
                    }
                }
                if ai.jobs.iter().any(|j| j.is_finished()) {
                    if small_button(ui, "Clear finished") {
                        ai.clear_finished();
                    }
                }
            });

            ui.add_space(8.0);
            Frame::NONE
                .fill(PURPLE_BG)
                .stroke(Stroke::new(1.0, Color32::from_rgb(221, 210, 242)))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("How it stays safe").size(11.5).strong().color(PURPLE));
                    ui.label(
                        RichText::new(
                            "The agent runs in a separate helper session with all tools disabled; it sees only the selected texts and returns a JSON suggestion. The app writes only the selected targets, in one transaction, provided the original content has not changed. Other messages and files are not touched. Selected texts are sent to your configured provider.",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                });
        });

    ui.add_space(3.0);
    ui.label(
        RichText::new(
            "Even if you close this panel, jobs finish in the background while the app stays open.",
        )
        .size(10.5)
        .color(TEXT_MUTED),
    );
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::NONE
        .fill(BG_WHITE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .inner_margin(Margin::same(11))
        .show(ui, add);
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).strong().color(TEXT_MAIN));
}

fn badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32, stroke: Color32) {
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(fg));
        });
}

fn stage_badge(ui: &mut egui::Ui, job: &crate::ai::AiJob) {
    let (text, fg, bg) = match &job.stage {
        JobStage::Applied(_) => ("Completed".to_string(), GREEN, GREEN_BG),
        JobStage::Failed(_) => ("Error".to_string(), RED, RED_BG),
        JobStage::Conflict => ("Conflict".to_string(), RED, RED_BG),
        JobStage::Cancelled => ("Cancelled".to_string(), TEXT_MUTED, BG_SOFT),
        JobStage::Ready => ("Awaiting review".to_string(), ACCENT_DARK, ACCENT_SOFT),
        JobStage::Running => ("Running".to_string(), PURPLE, PURPLE_BG),
        JobStage::Applying => ("Applying".to_string(), PURPLE, PURPLE_BG),
        JobStage::WaitingApply => ("Waiting to apply".to_string(), AMBER, AMBER_BG),
        JobStage::Queued => ("Queued".to_string(), AMBER, AMBER_BG),
    };
    badge(ui, &text, fg, bg, bg);
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn small_button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(text).size(11.5).color(TEXT_MAIN))
            .fill(BG_WHITE)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(7)
            .min_size(egui::vec2(0.0, 26.0)),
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
            .min_size(egui::vec2(140.0, 32.0)),
    )
    .clicked()
}
