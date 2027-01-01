use crate::ai::{AiWorkspace, JobStage};
use eframe::egui::{self, Color32, Frame, Margin, RichText, Stroke};

use crate::theme::*;

enum QueueAction {
    Apply(u64),
    Cancel(u64),
    Retry(u64),
    Remove(u64),
}

type Layout = egui::text::LayoutJob;
type Preview = (std::sync::Arc<Layout>, std::sync::Arc<Layout>);

fn cached_comparison(ctx: &egui::Context, dark: bool, old: &str, new: &str) -> Preview {
    let slot = egui::Id::unique("current_comparison");
    let key = slot.with((dark, old, new));
    if let Some((previous, preview)) = ctx.data(|d| d.get_temp::<(egui::Id, Preview)>(slot))
        && previous == key
    {
        return preview;
    }
    let (before, after) = comparison(palette(dark), old, new);
    let preview: Preview = (before.into(), after.into());
    ctx.data_mut(|d| d.insert_temp(slot, (key, preview.clone())));
    preview
}

fn comparison(p: &Palette, old: &str, new: &str) -> (Layout, Layout) {
    use similar::{ChangeTag, TextDiff};
    let mut before = Layout::default();
    let mut after = Layout::default();
    let diff = TextDiff::configure()
        .timeout(std::time::Duration::from_millis(30))
        .diff_words(old, new);
    for change in diff.iter_all_changes() {
        let (color, background) = match change.tag() {
            ChangeTag::Delete => (p.red, p.red_bg),
            ChangeTag::Insert => (p.green, p.green_bg),
            ChangeTag::Equal => (p.text_main, Color32::TRANSPARENT),
        };
        let format = egui::TextFormat {
            font_id: egui::FontId::proportional(14.0),
            color,
            background,
            ..Default::default()
        };
        if change.tag() != ChangeTag::Insert {
            before.append(change.value(), 0.0, format.clone());
        }
        if change.tag() != ChangeTag::Delete {
            after.append(change.value(), 0.0, format);
        }
    }
    (before, after)
}

pub(crate) fn compare(ui: &mut egui::Ui, left: &str, old: &str, right: &str, new: &str) {
    let p = palette(ui.visuals().dark_mode);
    let (before, after) = cached_comparison(ui.ctx(), ui.visuals().dark_mode, old, new);
    let pane = |ui: &mut egui::Ui, title: &str, color, layout: std::sync::Arc<Layout>| {
        ui.label(RichText::new(title).strong().color(color));
        if layout.text.is_empty() {
            ui.weak("(empty)");
        } else {
            ui.add(egui::Label::new(layout).wrap().selectable(true));
        }
    };
    if ui.available_width() >= 560. {
        ui.columns(2, |cols| {
            pane(&mut cols[0], left, p.red, before);
            pane(&mut cols[1], right, p.green, after);
        });
    } else {
        pane(ui, left, p.red, before);
        ui.separator();
        pane(ui, right, p.green, after);
    }
}

fn show_changes(ai: &AiWorkspace, ctx: &egui::Context, selected: &mut Option<(u64, usize)>) {
    let Some((id, mut index)) = selected.take() else {
        return;
    };
    let Some(job) = ai.jobs.iter().find(|j| j.id == id) else {
        return;
    };
    let changed: Vec<_> = job
        .changes
        .iter()
        .filter(|c| c.old_text != c.new_text)
        .collect();
    if changed.is_empty() {
        return;
    }
    index = index.min(changed.len() - 1);
    let mut open = true;
    egui::Window::new(format!("Changes · #{id}"))
        .id(egui::Id::unique(("changes_window", id)))
        .open(&mut open)
        .default_size([820., 470.])
        .min_width(300.)
        .show(ctx, |ui| {
            ui.label(format!("{} · {}", job.model.label(), job.status()));
            ui.horizontal(|ui| {
                if action_button(ui, "Previous", index > 0, ButtonKind::Secondary).clicked() {
                    index -= 1;
                }
                ui.label(format!("{} / {}", index + 1, changed.len()));
                if action_button(ui, "Next", index + 1 < changed.len(), ButtonKind::Secondary)
                    .clicked()
                {
                    index += 1;
                }
            });
            let change = changed[index];
            if let Some(target) = job.targets.iter().find(|t| t.key == change.key) {
                ui.strong(&target.label);
            }
            ui.separator();
            let cache = ui.scope_id().with((id, index));
            egui::ScrollArea::vertical()
                .id_salt(cache)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    compare(ui, "Before", &change.old_text, "After", &change.new_text);
                });
        });
    if open {
        *selected = Some((id, index));
    }
}

pub(crate) fn draw_panel(
    ai: &mut AiWorkspace,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    saving: bool,
    selected_session: Option<&str>,
) {
    let p = palette(ui.visuals().dark_mode);
    if !ai.queue_visible {
        ai.ensure_models(ctx);
    }
    let selection_id = ui.scope_id().with("changes_selection");
    let mut selected = ctx.data(|d| d.get_temp::<(u64, usize)>(selection_id));

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Edit with OpenCode")
                .size(16.0)
                .strong()
                .color(p.text_main),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, "Close") {
                ai.close_panel();
            }
        });
    });
    ui.horizontal(|ui| {
        for (queue, label) in [(false, "Compose"), (true, "Queue")] {
            if action_button(ui, label, true, ButtonKind::Tab(ai.queue_visible == queue)).clicked()
            {
                ai.queue_visible = queue;
            }
        }
        if !ai.jobs.is_empty() {
            ui.weak(ai.jobs.len().to_string());
        }
    });

    egui::ScrollArea::vertical()
        .id_salt(("ai_panel_scroll", ai.queue_visible))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !ai.queue_visible {
                model_picker(ui, ai, ctx);
                target_picker(ui, ai);
                instruction_editor(ui, ai, ctx, saving, selected_session);
            } else {
                queue(ui, ai, &mut selected);
            }
        });
    show_changes(ai, ctx, &mut selected);
    ctx.data_mut(|d| match selected {
        Some(value) => {
            d.insert_temp(selection_id, value);
        }
        None => d.remove::<(u64, usize)>(selection_id),
    });
}

fn model_picker(ui: &mut egui::Ui, ai: &mut AiWorkspace, ctx: &egui::Context) {
    let p = palette(ui.visuals().dark_mode);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_title(ui, "Model");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if small_button(ui, "Refresh") {
                    ai.refresh_models(ctx);
                }
            });
        });
        ui.add_space(4.0);
        if ai.models_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Loading models from OpenCode…")
                        .size(12.0)
                        .color(p.text_muted),
                );
            });
        } else if let Some(error) = ai.models_error.clone() {
            ui.label(RichText::new(error).size(11.5).color(p.red));
            if small_button(ui, "Try again") {
                ai.refresh_models(ctx);
            }
        } else {
            let selected_text = ai
                .selected_model
                .as_ref()
                .map(|m| m.label())
                .unwrap_or_else(|| "Select a model".to_string());
            let mut chosen = None;
            egui::ComboBox::from_id_salt("ai_model_combo")
                .selected_text(RichText::new(truncate(&selected_text, 38)).color(p.text_main))
                .width(ui.available_width())
                .height(290.0)
                .show_ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut ai.model_search)
                            .hint_text("Search models")
                            .desired_width(f32::INFINITY),
                    );
                    let query = ai.model_search.trim().to_lowercase();
                    let mut shown = 0usize;
                    for model in ai.models.iter() {
                        if !query.is_empty()
                            && ![&model.provider_id, &model.model_id, &model.name]
                                .iter()
                                .any(|s| s.to_lowercase().contains(&query))
                        {
                            continue;
                        }
                        shown += 1;
                        let selected = ai.selected_model.as_ref() == Some(model);
                        if ui.selectable_label(selected, model.label()).clicked() {
                            chosen = Some(model.clone());
                        }
                        if shown >= 160 {
                            ui.label(
                                RichText::new("Type to narrow the list.")
                                    .size(10.5)
                                    .color(p.text_muted),
                            );
                            break;
                        }
                    }
                    if shown == 0 {
                        ui.label(
                            RichText::new("No matching models.")
                                .size(12.0)
                                .color(p.text_muted),
                        );
                    }
                });
            if let Some(model) = chosen {
                ai.select_model(model);
            }
            if let Some(model) = ai.selected_model.clone()
                && !model.variants.is_empty()
            {
                ui.add_space(6.0);
                ui.label(RichText::new("Variant").size(11.5).color(p.text_muted))
                    .on_hover_text("Default leaves the choice to OpenCode.");
                let default_label = match model.default_variant.as_deref() {
                    Some(variant) => format!("Default ({})", variant_label(variant)),
                    None => "Default".to_string(),
                };
                let current = ai.selected_variant.clone();
                let selected_text = match current.as_deref() {
                    Some(variant) => variant_label(variant),
                    None => default_label.clone(),
                };
                let mut chosen_variant: Option<Option<String>> = None;
                egui::ComboBox::from_id_salt("ai_variant_combo")
                    .selected_text(RichText::new(selected_text).color(p.text_main))
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(current.is_none(), default_label)
                            .clicked()
                        {
                            chosen_variant = Some(None);
                        }
                        for variant in &model.variants {
                            let selected = current.as_deref() == Some(variant.as_str());
                            if ui
                                .selectable_label(selected, variant_label(variant))
                                .clicked()
                            {
                                chosen_variant = Some(Some(variant.clone()));
                            }
                        }
                    });
                if let Some(variant) = chosen_variant {
                    ai.selected_variant = variant;
                }
            }
        }
    });
}

fn target_picker(ui: &mut egui::Ui, ai: &mut AiWorkspace) {
    let p = palette(ui.visuals().dark_mode);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_title(ui, "Texts to edit");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} selected", ai.selected_count()))
                        .size(11.5)
                        .strong()
                        .color(p.accent_text),
                );
            });
        });
        ui.horizontal(|ui| {
            if small_button(ui, "Select all") {
                ai.toggle_all_targets(true);
            }
            if small_button(ui, "Clear") {
                ai.toggle_all_targets(false);
            }
            ui.label(
                RichText::new(format!("{} texts", ai.targets.len()))
                    .size(11.0)
                    .color(p.text_muted),
            );
        });
        ui.add_space(3.0);
        if ai.targets.is_empty() {
            ui.label(
                RichText::new("No editable user/assistant text in this session.")
                    .size(12.0)
                    .color(p.text_muted),
            );
        } else {
            let scroll_to_bottom = std::mem::take(&mut ai.targets_scroll_pending);
            egui::ScrollArea::vertical()
                .id_salt(("ai_targets_scroll", ai.targets_scroll_generation))
                .stick_to_bottom(true)
                .max_height(172.0)
                .auto_shrink([false, true])
                .show_rows(ui, 54., ai.targets.len(), |ui, range| {
                    for idx in range {
                        let key = &ai.targets[idx].key;
                        let label = &ai.targets[idx].label;
                        let preview = ai.targets[idx].preview();
                        let mut checked = ai.selected_targets.contains(key);
                        let response = ui
                            .push_id(("ai_target", &key), |ui| {
                                Frame::NONE
                                    .fill(if checked {
                                        p.accent_soft
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::new(
                                        1.0,
                                        if checked { p.accent } else { p.border_soft },
                                    ))
                                    .corner_radius(7)
                                    .inner_margin(Margin::symmetric(7, 6))
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.;
                                        ui.set_width(ui.available_width());
                                        ui.set_min_height(40.);
                                        ui.horizontal(|ui| {
                                            let response = ui.checkbox(&mut checked, "");
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(label).size(11.0).strong().color(
                                                        if checked {
                                                            p.accent_text
                                                        } else {
                                                            p.text_muted
                                                        },
                                                    ),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(preview)
                                                            .size(11.5)
                                                            .color(p.text_main),
                                                    )
                                                    .truncate(),
                                                );
                                            });
                                            response
                                                .on_hover_ui(|ui| {
                                                    ui.label(&ai.targets[idx].original);
                                                })
                                                .changed()
                                        })
                                        .inner
                                    })
                                    .inner
                            })
                            .inner;
                        if response {
                            ai.select_target(idx, checked);
                        }
                    }
                });
            if scroll_to_bottom {
                ui.ctx()
                    .request_discard("Start texts to edit at the bottom");
            }
        }
    });
}

fn instruction_editor(
    ui: &mut egui::Ui,
    ai: &mut AiWorkspace,
    ctx: &egui::Context,
    saving: bool,
    selected_session: Option<&str>,
) {
    let p = palette(ui.visuals().dark_mode);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        section_title(ui, "Instruction");
        ui.add(
            egui::TextEdit::multiline(&mut ai.instruction)
                .hint_text("Describe what to change…")
                .desired_rows(4)
                .desired_width(f32::INFINITY)
                .frame(Frame::NONE),
        );
        ui.add_space(4.0);
        ui.checkbox(&mut ai.auto_apply, "Apply automatically when ready")
            .on_hover_text("Turn off to review changes before saving.");
        ui.add_space(6.0);
        let chars = ai.selected_char_count();
        ui.label(
            RichText::new(format!("Selected text: {chars} characters"))
                .size(11.0)
                .color(if chars > 120_000 { p.red } else { p.text_muted }),
        );
        let session_ok =
            selected_session.is_some() && selected_session == ai.target_session.as_deref();
        let can_enqueue = !saving
            && session_ok
            && ai.selected_model.is_some()
            && !ai.instruction.trim().is_empty()
            && ai.selected_count() > 0;
        if primary_button(ui, "Edit with OpenCode", can_enqueue)
            && let Some(session_id) = selected_session
        {
            match ai.enqueue(session_id) {
                Ok(_) => {
                    ai.queue_visible = true;
                    ctx.request_repaint();
                }
                Err(error) => ai.try_message = error,
            }
        }
        if !session_ok {
            ui.label(
                RichText::new(
                    "The target session changed; select the session and mark the texts again.",
                )
                .size(11.0)
                .color(p.amber),
            );
        } else if saving {
            ui.label(
                RichText::new("Saving is in progress; you can add a new job when it finishes.")
                    .size(11.0)
                    .color(p.amber),
            );
        }
        if !ai.try_message.is_empty() {
            ui.add_space(4.0);
            let is_error = !ai.try_message.starts_with('#');
            ui.label(
                RichText::new(&ai.try_message)
                    .size(11.5)
                    .color(if is_error { p.red } else { p.green }),
            );
        }
    });

    ui.weak("Selected text is sent to your model provider.");
}

fn queue(ui: &mut egui::Ui, ai: &mut AiWorkspace, selected: &mut Option<(u64, usize)>) {
    let p = palette(ui.visuals().dark_mode);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            section_title(ui, "Jobs");
            let active = ai.jobs.iter().filter(|j| !j.is_finished()).count();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} active · {} total", active, ai.jobs.len()))
                        .size(11.5)
                        .color(p.text_muted),
                );
            });
        });
        ui.add_space(3.0);
        if ai.jobs.is_empty() {
            ui.weak("No jobs yet. Open Compose to create one.");
        } else {
            let mut actions: Vec<QueueAction> = Vec::new();
            for job in ai.jobs.iter().rev() {
                Frame::NONE
                    .fill(p.bg_soft)
                    .stroke(Stroke::new(1.0, p.border_soft))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(9, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("#{}", job.id))
                                    .size(11.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            let model_name = match job.model.variant.as_deref() {
                                Some(variant) => {
                                    format!("{} · {}", job.model.name, variant_label(variant))
                                }
                                None => job.model.name.clone(),
                            };
                            ui.label(
                                RichText::new(truncate(&model_name, 28))
                                    .size(11.5)
                                    .strong()
                                    .color(p.text_main),
                            )
                            .on_hover_text(job.model.label());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    stage_badge(ui, job);
                                },
                            );
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} texts · {}",
                                job.targets.len(),
                                job.status()
                            ))
                            .size(11.5)
                            .color(p.text_main),
                        );
                        if let Some(notice) = job.notice.as_deref() {
                            let color = match job.stage {
                                JobStage::Conflict | JobStage::Failed(_) => p.red,
                                JobStage::Applied(_) => p.green,
                                _ => p.amber,
                            };
                            ui.label(RichText::new(notice).size(11.0).color(color));
                        }
                        if let JobStage::Failed(error) = &job.stage {
                            ui.label(RichText::new(error).size(11.5).color(p.red));
                        }
                        ui.horizontal(|ui| match job.stage {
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
                                    ui.label(
                                        RichText::new("Cancelling…").size(11.0).color(p.text_muted),
                                    );
                                } else if small_button(ui, "Cancel") {
                                    actions.push(QueueAction::Cancel(job.id));
                                }
                            }
                            JobStage::Applying => {
                                ui.spinner();
                                ui.label(RichText::new("Writing…").size(11.0).color(p.text_muted));
                            }
                            JobStage::Failed(_) | JobStage::Conflict => {
                                if action_button(
                                    ui,
                                    "Retry with selected model",
                                    true,
                                    ButtonKind::Compact,
                                )
                                .on_hover_text(
                                    "Runs the job again with the model selected in the Model box.",
                                )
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
                        });
                        if !job.changes.is_empty() {
                            let count = job
                                .changes
                                .iter()
                                .filter(|c| c.new_text != c.old_text)
                                .count();
                            if count == 0 {
                                ui.weak("No changes");
                            } else if small_button(ui, &format!("Show Changes · {count}")) {
                                *selected = Some((job.id, 0));
                            }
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
        if ai.jobs.iter().any(|j| j.is_finished()) && small_button(ui, "Clear finished") {
            ai.clear_finished();
        }
    });

    ui.weak("Jobs continue while the app is open.");
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let p = palette(ui.visuals().dark_mode);
    Frame::NONE
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border_soft))
        .corner_radius(10)
        .inner_margin(Margin::same(11))
        .show(ui, add);
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui.visuals().dark_mode);
    ui.label(RichText::new(text).size(14.0).strong().color(p.text_main));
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
    let p = palette(ui.visuals().dark_mode);
    let (text, fg, bg) = match &job.stage {
        JobStage::Applied(_) => ("Completed".to_string(), p.green, p.green_bg),
        JobStage::Failed(_) => ("Error".to_string(), p.red, p.red_bg),
        JobStage::Conflict => ("Conflict".to_string(), p.red, p.red_bg),
        JobStage::Cancelled => ("Cancelled".to_string(), p.text_muted, p.bg_soft),
        JobStage::Ready => ("Awaiting review".to_string(), p.accent_text, p.accent_soft),
        JobStage::Running => ("Running".to_string(), p.purple, p.purple_bg),
        JobStage::Applying => ("Applying".to_string(), p.purple, p.purple_bg),
        JobStage::WaitingApply => ("Waiting to apply".to_string(), p.amber, p.amber_bg),
        JobStage::Queued => ("Queued".to_string(), p.amber, p.amber_bg),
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

fn variant_label(variant: &str) -> String {
    match variant {
        "xhigh" => "Extra high".to_string(),
        "none" => "None".to_string(),
        _ => {
            let mut chars = variant.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

fn small_button(ui: &mut egui::Ui, text: &str) -> bool {
    action_button(ui, text, true, ButtonKind::Compact).clicked()
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    action_button(ui, text, enabled, ButtonKind::Primary(140.)).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_preserves_text_and_marks_only_changed_words() {
        let (before, after) = comparison(&LIGHT, "İlk eski satır\n🙂", "İlk yeni satır\n🙂");
        for (job, expected, word, bg) in [
            (before, "İlk eski satır\n🙂", "eski", LIGHT.red_bg),
            (after, "İlk yeni satır\n🙂", "yeni", LIGHT.green_bg),
        ] {
            assert_eq!(job.text, expected);
            let marked: String = job
                .sections
                .iter()
                .filter(|s| s.format.background == bg)
                .map(|s| &job.text[usize::from(s.byte_range.start)..usize::from(s.byte_range.end)])
                .collect();
            assert_eq!(marked, word);
        }
    }

    #[test]
    fn preview_reuses_layout_until_theme_or_content_changes() {
        let ctx = egui::Context::default();
        let first = cached_comparison(&ctx, false, "old", "new");
        let next = cached_comparison(&ctx, false, "old", "new");
        assert!(std::sync::Arc::ptr_eq(&first.0, &next.0));
        let dark = cached_comparison(&ctx, true, "old", "new");
        assert_eq!(dark.0.sections[0].format.color, DARK.red);
        assert_eq!(
            cached_comparison(&ctx, true, "old", "updated").1.text,
            "updated"
        );
    }
    #[test]
    fn comparison_preserves_insertions_and_deletions() {
        for (old, new) in [("", "added"), ("removed", ""), ("a\nb", "a b")] {
            let (before, after) = comparison(&LIGHT, old, new);
            assert_eq!(before.text, old);
            assert_eq!(after.text, new);
        }
    }

    #[test]
    fn texts_to_edit_starts_scrolled_to_the_bottom() {
        let mut ai = AiWorkspace::new();
        ai.visible = true;
        let messages: Vec<_> = (0..40)
            .map(|i| crate::model::MessageItem {
                id: format!("m{i}"),
                seq: i,
                role: "user".into(),
                created_ms: i,
                parts: vec![crate::model::PartItem {
                    ordinal: 0,
                    kind: "text".into(),
                    editable: true,
                    text: format!("target {i}"),
                }],
            })
            .collect();
        ai.load_targets("s1", &messages);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500., 800.),
                )),
                ..Default::default()
            },
            |ui| target_picker(ui, &mut ai),
        );
        out.textures_delta.clear();
        let labels: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    Some(t.galley.text().to_owned())
                } else {
                    None
                }
            })
            .collect();
        assert!(
            labels.iter().any(|l| l == "target 39"),
            "newest target not visible: {labels:?}"
        );
        assert!(
            !labels.iter().any(|l| l == "target 0"),
            "oldest target should start scrolled off: {labels:?}"
        );
    }
}
