//! Local-only search and previous-version previews. Neither workflow writes to SQLite.
use crate::{
    app::{EditorApp, format_ms, role_label},
    db,
    model::TextTarget,
    theme::*,
};
use eframe::egui;
use rusqlite::{Connection, OpenFlags};
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const RESULT_LIMIT: usize = 100;
const LOG_LIMIT: u64 = 16 * 1024 * 1024;

pub struct Hit {
    pub session: String,
    pub id: String,
    title: String,
    role: String,
    pub preview: String,
}

pub struct Version {
    time: i64,
    pub text: String,
}

pub fn versions(path: &Path, target: &TextTarget) -> Result<Vec<Version>, String> {
    let mut file = match std::fs::File::open(db::undo_log_path(path)) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("Cannot open history: {e}")),
    };
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let start = size.saturating_sub(LOG_LIMIT);
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(LOG_LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let mut rows = bytes.split(|b| *b == b'\n');
    if start > 0 {
        rows.next();
    }
    let mut result = Vec::new();
    for line in rows.rev() {
        let Ok(entry) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        let matches = match target {
            TextTarget::UserMessage { message_id } => {
                entry["table"] == "session_message"
                    && entry["id"] == message_id.as_str()
                    && entry["type"] == "user"
                    && entry["ordinal"].is_null()
                    && entry["field"] == "text"
            }
            TextTarget::CompactionSummary { message_id } => {
                entry["table"] == "session_message"
                    && entry["id"] == message_id.as_str()
                    && entry["type"] == "compaction"
                    && entry["ordinal"].is_null()
                    && entry["field"] == "summary"
            }
            TextTarget::AssistantPart {
                message_id,
                ordinal,
            } => {
                entry["table"] == "session_part"
                    && entry["id"] == message_id.as_str()
                    && entry["ordinal"].as_i64() == Some(*ordinal)
                    && matches!(entry["type"].as_str(), Some("text" | "reasoning"))
                    && entry["field"] == "text"
            }
        };
        if matches
            && let (Some(time), Some(text)) =
                (entry["time_ms"].as_i64(), entry["old_value"].as_str())
        {
            result.push(Version {
                time,
                text: text.into(),
            });
            if result.len() == 50 {
                break;
            }
        }
    }
    Ok(result)
}

fn snippet(text: &str, query: &str, plain: &str) -> Option<String> {
    let folded = db::fold_turkish(text);
    let index = if let Some(i) = folded.find(query) {
        folded[..i].chars().count()
    } else {
        let lower = text.to_lowercase();
        lower[..lower.find(plain)?].chars().count()
    };
    let skip = index.saturating_sub(42);
    let mut preview = if skip > 0 {
        "…".to_owned()
    } else {
        String::new()
    };
    let mut chars = text.chars().skip(skip);
    preview.extend(
        chars
            .by_ref()
            .take(155)
            .map(|c| if c.is_whitespace() { ' ' } else { c }),
    );
    if chars.next().is_some() {
        preview.push('…');
    }
    Some(preview)
}

pub fn search(path: &Path, q: &str, thinking: bool, stop: &AtomicBool) -> Result<Vec<Hit>, String> {
    if q.trim().is_empty() || stop.load(Ordering::Relaxed) {
        return Ok(vec![]);
    }
    let db_error = |e| db::friendly_error(&e);
    let conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db_error)?;
    conn.busy_timeout(Duration::from_millis(300))
        .map_err(db_error)?;
    let sessions = db::list_sessions(&conn).map_err(db_error)?;
    let mut stmt=conn.prepare(
        "SELECT m.id,m.type,p.type,
           CASE WHEN m.type='assistant' THEN CASE WHEN json_valid(p.data) THEN json_extract(p.data,'$.text') END
                WHEN json_valid(m.data) THEN json_extract(m.data,CASE WHEN m.type='compaction' THEN '$.summary' ELSE '$.text' END) END
         FROM session_message m LEFT JOIN session_part p ON m.type='assistant' AND p.message_id=m.id AND p.session_id=m.session_id
         WHERE m.session_id=?1 AND (m.type IN ('user','compaction') OR
           (m.type='assistant' AND (p.type='text' OR (?2 AND p.type='reasoning'))))
         ORDER BY m.seq DESC,p.ordinal DESC"
    ).map_err(db_error)?;
    let query = db::fold_turkish(q.trim());
    let plain = q.trim().to_lowercase();
    let mut hits = Vec::new();
    for session in sessions {
        if stop.load(Ordering::Relaxed) {
            return Ok(vec![]);
        }
        let mut rows = stmt
            .query(rusqlite::params![session.id, thinking])
            .map_err(db_error)?;
        while let Some(row) = rows.next().map_err(db_error)? {
            if stop.load(Ordering::Relaxed) {
                return Ok(vec![]);
            }
            let Ok(text) = row.get_ref(3).map_err(db_error)?.as_str() else {
                continue;
            };
            let Some(preview) = snippet(text, &query, &plain) else {
                continue;
            };
            let role = if row
                .get::<_, Option<String>>(2)
                .map_err(db_error)?
                .as_deref()
                == Some("reasoning")
            {
                "Thinking".into()
            } else {
                role_label(&row.get::<_, String>(1).map_err(db_error)?).to_owned()
            };
            hits.push(Hit {
                session: session.id.clone(),
                id: row.get(0).map_err(db_error)?,
                title: session.title.clone(),
                role,
                preview,
            });
            if hits.len() == RESULT_LIMIT {
                return Ok(hits);
            }
        }
    }
    Ok(hits)
}

struct ReadTask<T> {
    rx: mpsc::Receiver<Result<Vec<T>, String>>,
    stop: Arc<AtomicBool>,
}

impl<T> Drop for ReadTask<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

enum Results<T> {
    Pending(ReadTask<T>),
    Ready(Vec<T>),
    Failed(String),
}

impl<T: Send + 'static> Results<T> {
    fn start(
        ctx: &egui::Context,
        read: impl FnOnce(&AtomicBool) -> Result<Vec<T>, String> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = read(&cancel);
            if tx.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
        Self::Pending(ReadTask { rx, stop })
    }
    fn get(&mut self, ui: &mut egui::Ui) -> Option<&[T]> {
        if let Self::Pending(task) = self {
            *self = match task.rx.try_recv() {
                Ok(Ok(data)) => Self::Ready(data),
                Ok(Err(error)) => Self::Failed(error),
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    return None;
                }
                Err(_) => Self::Failed("Read interrupted.".into()),
            };
        }
        match self {
            Self::Ready(data) => Some(data),
            Self::Failed(error) => {
                ui.colored_label(palette(ui.visuals().dark_mode).red, error.as_str());
                None
            }
            _ => None,
        }
    }
}

pub struct Dialog(View);
enum View {
    Search {
        query: String,
        thinking: bool,
        focus: bool,
        due: Option<Instant>,
        results: Results<Hit>,
        index: usize,
    },
    History {
        target: TextTarget,
        index: usize,
        results: Results<Version>,
    },
    Conflict {
        target: TextTarget,
        reviewed: Option<String>,
    },
}

impl Dialog {
    pub fn find() -> Self {
        Self(View::Search {
            query: String::new(),
            thinking: false,
            focus: true,
            due: None,
            results: Results::Ready(vec![]),
            index: 0,
        })
    }
    pub fn conflict(app: &EditorApp) -> Option<Self> {
        let target = app.editing.as_ref()?.target.clone();
        let reviewed = app.latest(&target).map(str::to_owned);
        Some(Self(View::Conflict { target, reviewed }))
    }
    pub fn history(app: &EditorApp, ctx: &egui::Context) -> Option<Self> {
        let target = app.editing.as_ref()?.target.clone();
        let path = app.db_path.clone();
        let key = target.clone();
        Some(Self(View::History {
            target,
            index: 0,
            results: Results::start(ctx, move |_| versions(&path, &key)),
        }))
    }
}

pub fn draw(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };
    let mut close = false;
    let response = egui::Modal::new(egui::Id::unique("library")).show(ctx, |ui| {
        let area = ctx.content_rect();
        ui.set_width((area.width() - 72.).clamp(260., 740.));
        ui.horizontal(|ui| {
            ui.heading(match dialog.0 {
                View::Search { .. } => "Search all sessions",
                View::History { .. } => "Version history",
                View::Conflict { .. } => "Review conflict",
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = action_button(ui, "Close", true, ButtonKind::Compact).clicked();
            });
        });
        draw_view(&mut dialog.0, app, ui, ctx, &mut close);
    });
    if !close && !response.should_close() {
        app.dialog = Some(dialog);
    }
}

fn draw_view(
    view: &mut View,
    app: &mut EditorApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    close: &mut bool,
) {
    let area = ctx.content_rect();
    match view {
        View::Search {
            query,
            thinking,
            focus,
            due,
            results,
            index,
        } => {
            let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
            let up = key(egui::Key::ArrowUp);
            let down = key(egui::Key::ArrowDown);
            let enter = key(egui::Key::Enter);
            let field = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("Search messages and summaries…")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(focus) {
                field.request_focus();
            }
            let include = ui.checkbox(thinking, "Include thinking");
            if field.changed() || include.changed() {
                *index = 0;
                *results = Results::Ready(vec![]);
                *due = Some(Instant::now() + Duration::from_millis(280));
            }
            if query.trim().is_empty() {
                ui.weak("Local search · newest sessions first · up to 100 matches");
                return;
            }
            if let Some(time) = *due {
                if time > Instant::now() {
                    ctx.request_repaint_after(time.saturating_duration_since(Instant::now()));
                    ui.weak("Searching…");
                    return;
                }
                let (path, q, include) = (app.db_path.clone(), query.clone(), *thinking);
                *results = Results::start(ctx, move |stop| search(&path, &q, include, stop));
                *due = None;
            }
            let Some(hits) = results.get(ui) else {
                return;
            };
            if hits.is_empty() {
                ui.weak("No matches. Try a shorter phrase.");
                return;
            }
            if up {
                *index = index.saturating_sub(1);
            }
            if down {
                *index = (*index + 1).min(hits.len() - 1);
            }
            ui.weak(format!(
                "{} matches | Up/Down to navigate | Enter to open",
                hits.len()
            ));
            egui::ScrollArea::vertical()
                .id_salt(("hits", &query, *thinking))
                .max_height(area.height() * 0.50)
                .show(ui, |ui| {
                    for (i, hit) in hits.iter().enumerate() {
                        let text = format!("{}   ·   {}\n{}", hit.title, hit.role, hit.preview);
                        let row = ui.add_sized(
                            [ui.available_width(), 48.],
                            egui::Button::new(text).selected(i == *index).wrap(),
                        );
                        if i == *index && (up || down) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() || (enter && i == *index) {
                            app.open_session(&hit.session, ctx);
                            if app.selected_session.as_deref() == Some(&hit.session)
                                && app.loading()
                            {
                                app.message_search = hit.id.clone();
                                app.search.clear();
                                *close = true;
                            }
                            break;
                        }
                    }
                });
        }
        View::History {
            target,
            index,
            results,
        } => {
            let Some(edit) = app.editing.as_ref().filter(|e| e.target == *target) else {
                *close = true;
                return;
            };
            let Some(entries) = results.get(ui) else {
                return;
            };
            if entries.is_empty() {
                ui.weak("No previous text found in the recent undo log.");
                return;
            }
            ui.horizontal_wrapped(|ui| {
                if action_button(ui, "Newer", *index > 0, ButtonKind::Compact).clicked() {
                    *index -= 1;
                }
                ui.label(format!("{} / {}", *index + 1, entries.len()));
                if action_button(ui, "Older", *index + 1 < entries.len(), ButtonKind::Compact)
                    .clicked()
                {
                    *index += 1;
                }
                ui.weak(format!("Before {}", format_ms(entries[*index].time)));
            });
            let version = &entries[*index];
            egui::ScrollArea::vertical()
                .id_salt(("versions", *index))
                .max_height(area.height() * 0.48)
                .show(ui, |ui| {
                    crate::ai_ui::compare(
                        ui,
                        "Editor",
                        &edit.buffer,
                        "Previous text",
                        &version.text,
                    );
                });
            let clean = !app.has_unsaved_changes() && !app.draft_conflict && !app.is_saving();
            let different = version.text != edit.buffer;
            if !clean {
                ui.weak("Save or cancel your draft first. You can still copy this version.");
            }
            ui.horizontal(|ui| {
                if action_button(
                    ui,
                    "Use as draft",
                    clean && different,
                    ButtonKind::Primary(104.),
                )
                .clicked()
                {
                    *close = app.restore_draft(target, &version.text);
                }
                if action_button(ui, "Copy version", true, ButtonKind::Secondary).clicked() {
                    ctx.copy_text(version.text.clone());
                }
            });
        }
        View::Conflict { target, reviewed } => {
            let Some(edit) = app.editing.as_ref().filter(|e| e.target == *target) else {
                *close = true;
                return;
            };
            let latest = app.latest(target);
            let changed = latest != reviewed.as_deref();
            if changed {
                ui.weak("OpenCode changed this message again. Reopen the comparison to see the latest text.");
            } else if reviewed.is_none() {
                ui.weak("The original is no longer editable. Copy your draft before closing the editor.");
            } else {
                ui.weak("Keeping your draft does not write to the database. Save will replace the reviewed text.");
            }
            egui::ScrollArea::vertical()
                .id_salt("conflict_diff")
                .max_height(area.height() * 0.48)
                .show(ui, |ui| {
                    crate::ai_ui::compare(
                        ui,
                        "OpenCode",
                        reviewed.as_deref().unwrap_or(""),
                        "Your draft",
                        &edit.buffer,
                    );
                });
            if action_button(ui, "Copy draft", true, ButtonKind::Secondary).clicked() {
                ctx.copy_text(edit.buffer.clone());
            }
            if action_button(
                ui,
                "Keep my draft",
                !changed && reviewed.is_some() && app.draft_conflict,
                ButtonKind::Primary(120.),
            )
            .clicked()
                && let Some(original) = reviewed
            {
                *close = app.keep_draft(target, original);
            }
        }
    }
}
