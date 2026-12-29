use crate::db::{
    backup_database, fold_turkish, friendly_error, list_sessions, load_messages,
    unique_backup_path, update_text_with_undo,
};
use crate::model::{MessageItem, PartItem, SessionSummary, TextTarget};
use crate::transfer::{
    TAIL_FORMAT, append_tail_json, export_session_json, export_tail_json, import_session_json,
};
use eframe::egui;
use rusqlite::Connection;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Debug, Clone)]
pub struct EditState {
    pub target: TextTarget,
    pub buffer: String,
    pub original: String,
    pub label: String,
}

struct SaveOutcome {
    label: String,
    target: TextTarget,
    new_text: String,
    result: Result<(), String>,
}

struct PendingLoad {
    generation: u64,
    result: Receiver<Result<Vec<MessageItem>, String>>,
}

pub struct EditorApp {
    pending_load: Option<PendingLoad>,
    pub conn: Option<Connection>,
    pub db_path: PathBuf,
    pub sessions: Vec<SessionSummary>,
    pub search: String,
    pub selected_session: Option<String>,
    pub messages: Vec<MessageItem>,
    pub editing: Option<EditState>,
    pub message_search: String,
    pub status: String,
    pub status_is_error: bool,
    pub backup_done: bool,
    pub startup_error: Option<String>,
    pub show_about: bool,
    pub renderer: String,
    pub icon: Option<egui::TextureHandle>,
    pub(crate) message_scroll_generation: u64,
    pub(crate) pending_scroll_to_bottom: bool,
    pub(crate) tail_count: usize,
    loaded_version: Option<i64>,
    pub(crate) heights: Vec<f32>,
    matches: Option<(String, std::sync::Arc<[usize]>)>,
    session_matches: Option<(String, Arc<[usize]>)>,
    pub(crate) groups: Arc<[(usize, usize)]>,
    pending_save: Option<Receiver<SaveOutcome>>,
    pub ai: crate::ai::AiWorkspace,
}

impl EditorApp {
    pub fn new(conn: Connection, db_path: PathBuf) -> Self {
        let mut app = Self {
            conn: Some(conn),
            pending_load: None,
            db_path,
            sessions: Vec::new(),
            search: String::new(),
            selected_session: None,
            messages: Vec::new(),
            editing: None,
            message_search: String::new(),
            status: "Ready. Select a session on the left.".to_string(),
            status_is_error: false,
            backup_done: false,
            startup_error: None,
            show_about: false,
            renderer: String::new(),
            icon: None,
            tail_count: 10,
            loaded_version: None,
            heights: Vec::new(),
            matches: None,
            session_matches: None,
            groups: Arc::default(),
            message_scroll_generation: 0,
            pending_scroll_to_bottom: false,
            pending_save: None,
            ai: crate::ai::AiWorkspace::new(),
        };
        app.reload_sessions();
        app
    }

    pub fn with_error(db_path: PathBuf, message: String) -> Self {
        Self {
            conn: None,
            pending_load: None,
            db_path,
            sessions: Vec::new(),
            search: String::new(),
            selected_session: None,
            messages: Vec::new(),
            editing: None,
            message_search: String::new(),
            status: String::new(),
            status_is_error: true,
            backup_done: false,
            startup_error: Some(message),
            show_about: false,
            renderer: String::new(),
            icon: None,
            tail_count: 10,
            loaded_version: None,
            heights: Vec::new(),
            matches: None,
            session_matches: None,
            groups: Arc::default(),
            message_scroll_generation: 0,
            pending_scroll_to_bottom: false,
            pending_save: None,
            ai: crate::ai::AiWorkspace::new(),
        }
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.pending_save.is_some()
    }

    pub(crate) fn set_status(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.status_is_error = false;
    }

    pub(crate) fn set_error(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.status_is_error = true;
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|edit| edit.buffer != edit.original)
    }

    pub(crate) fn warn_unsaved(&mut self) {
        self.set_error("You have unsaved changes; Save or Cancel first.");
    }

    fn save_pending(&mut self) -> bool {
        if self.pending_save.is_some() {
            self.set_error("Saving is in progress; please wait.");
            true
        } else {
            false
        }
    }

    pub fn begin_edit(&mut self, target: TextTarget, original: String, label: String) {
        if self.save_pending() {
            return;
        }
        if self.ai.has_active_apply() {
            self.set_error("OpenCode is applying changes; please wait.");
            return;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return;
        }
        self.ai.close_panel();
        self.editing = Some(EditState {
            target,
            buffer: original.clone(),
            original,
            label,
        });
    }

    pub fn cancel_edit(&mut self) {
        if self.save_pending() {
            return;
        }
        self.editing = None;
        self.set_status("Editing cancelled.");
    }

    fn begin_selection(&mut self, id: &str) -> bool {
        if self.save_pending() {
            return false;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return false;
        }
        self.selected_session = Some(id.to_string());
        self.editing = None;
        self.message_search.clear();
        self.message_scroll_generation = self.message_scroll_generation.wrapping_add(1);
        self.pending_scroll_to_bottom = true;
        true
    }

    pub fn select_session(&mut self, id: &str) {
        if !self.begin_selection(id) {
            return;
        }
        self.reload_messages();
    }

    pub fn loading(&self) -> bool {
        self.pending_load.is_some()
    }

    pub fn open_session(&mut self, id: &str, ctx: &egui::Context) {
        if !self.begin_selection(id) {
            return;
        }
        self.ai.close_panel();
        self.messages.clear();
        self.groups = Arc::default();
        self.matches = None;
        self.heights.clear();
        self.set_status("");
        // Coalesce rapid selections: only the newest request follows the active read.
        if !self.loading() {
            self.start_load(ctx);
        }
    }

    fn start_load(&mut self, ctx: &egui::Context) {
        let Some(id) = self.selected_session.clone() else {
            return;
        };
        // The delete guard compares data_version on this same connection.
        self.loaded_version = self
            .conn
            .as_ref()
            .and_then(|c| c.query_row("PRAGMA data_version", [], |r| r.get(0)).ok());
        let path = self.db_path.clone();
        let (tx, result) = mpsc::channel();
        let ctx = ctx.clone();
        self.pending_load = Some(PendingLoad {
            generation: self.message_scroll_generation,
            result,
        });
        std::thread::spawn(move || {
            let messages = crate::db::open_db(&path)
                .and_then(|conn| load_messages(&conn, &id))
                .map_err(|e| format!("Could not load messages: {}", friendly_error(&e)));
            let _ = tx.send(messages);
            ctx.request_repaint();
        });
    }

    pub fn poll_load(&mut self, ctx: &egui::Context) {
        let Some(load) = &self.pending_load else {
            return;
        };
        let result = match load.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Session loading stopped unexpectedly.".into()),
        };
        let obsolete = load.generation != self.message_scroll_generation;
        self.pending_load = None;
        if obsolete {
            self.start_load(ctx);
            return;
        }
        match result {
            Ok(messages) => self.messages = messages,
            Err(message) => self.set_error(message),
        }
    }

    #[cfg(test)]
    fn filtered_messages(&mut self) -> Vec<&MessageItem> {
        self.filtered_indices()
            .iter()
            .map(|&i| &self.messages[i])
            .collect()
    }

    pub(crate) fn session_indices(&mut self) -> Arc<[usize]> {
        let query = self.search.trim();
        if let Some((last, rows)) = &self.session_matches
            && last == query
        {
            return rows.clone();
        }
        let rows: Arc<[usize]> = crate::db::filter_sessions(&self.sessions, query).into();
        self.session_matches = Some((query.to_owned(), rows.clone()));
        rows
    }

    pub(crate) fn filtered_indices(&mut self) -> std::sync::Arc<[usize]> {
        let trimmed = self.message_search.trim();
        if let Some((query, indices)) = &self.matches {
            if query == trimmed {
                return indices.clone();
            }
        }
        let q_turkish = fold_turkish(trimmed);
        let q_plain = trimmed.to_lowercase();
        let indices: Vec<_> = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, msg)| {
                if trimmed.is_empty() {
                    return true;
                }
                let haystacks = std::iter::once(msg.id.as_str())
                    .chain(std::iter::once(role_label(&msg.role)))
                    .chain(msg.parts.iter().map(|part| part.text.as_str()));
                haystacks.into_iter().any(|text| {
                    fold_turkish(text).contains(&q_turkish)
                        || text.to_lowercase().contains(&q_plain)
                })
            })
            .map(|(i, _)| i)
            .collect();
        self.groups = indices
            .chunk_by(|&a, &b| {
                b == a + 1
                    && self.messages[a].role == "assistant"
                    && self.messages[b].role == "assistant"
            })
            .map(|group| (group[0], group.len()))
            .collect();
        let result: std::sync::Arc<[usize]> = indices.into();
        self.matches = Some((trimmed.into(), result.clone()));
        result
    }

    pub(crate) fn part_target(msg: &MessageItem, part: &PartItem) -> TextTarget {
        if msg.role == "user" {
            TextTarget::UserMessage {
                message_id: msg.id.clone(),
            }
        } else if msg.role == "compaction" {
            TextTarget::CompactionSummary {
                message_id: msg.id.clone(),
            }
        } else {
            TextTarget::AssistantPart {
                message_id: msg.id.clone(),
                ordinal: part.ordinal,
            }
        }
    }

    pub(crate) fn is_target_in_message(&self, message_id: &str) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|edit| match &edit.target {
                TextTarget::UserMessage { message_id: id } => id == message_id,
                TextTarget::AssistantPart { message_id: id, .. } => id == message_id,
                TextTarget::CompactionSummary { message_id: id } => id == message_id,
            })
    }

    pub fn refresh(&mut self) {
        if self.save_pending() {
            return;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return;
        }
        self.reload_sessions();
        self.reload_messages();
    }

    fn try_reload_sessions(&mut self) -> Result<(), String> {
        let result = match self.conn.as_ref() {
            Some(conn) => list_sessions(conn),
            None => return Ok(()),
        };
        match result {
            Ok(sessions) => {
                self.sessions = sessions;
                self.session_matches = None;
                if let Some(selected) = &self.selected_session {
                    if !self.sessions.iter().any(|s| &s.id == selected) {
                        self.selected_session = None;
                        self.messages.clear();
                        self.ai.close_panel();
                        self.matches = None;
                    }
                }
                Ok(())
            }
            Err(e) => Err(format!("Could not load sessions: {}", friendly_error(&e))),
        }
    }

    pub fn reload_sessions(&mut self) {
        if let Err(message) = self.try_reload_sessions() {
            self.set_error(message);
        }
    }

    fn try_reload_messages(&mut self) -> Result<(), String> {
        self.pending_load = None;
        self.matches = None;
        self.heights.clear();
        let Some(id) = self.selected_session.clone() else {
            self.messages.clear();
            return Ok(());
        };
        let result = match self.conn.as_ref() {
            Some(conn) => {
                self.loaded_version = conn.query_row("PRAGMA data_version", [], |r| r.get(0)).ok();
                load_messages(conn, &id)
            }
            None => return Ok(()),
        };
        match result {
            Ok(messages) => {
                self.messages = messages;
                if self.ai.visible {
                    self.ai.load_targets(&id, &self.messages);
                }
                Ok(())
            }
            Err(e) => Err(format!("Could not load messages: {}", friendly_error(&e))),
        }
    }

    pub fn reload_messages(&mut self) {
        if let Err(message) = self.try_reload_messages() {
            self.set_error(message);
        }
    }

    fn ensure_backup(&mut self) -> bool {
        let backup_result = {
            let Some(conn) = self.conn.as_ref() else {
                self.set_error("No database connection.");
                return false;
            };
            let backup_path = unique_backup_path(&self.db_path, chrono::Local::now());
            backup_database(conn, &backup_path)
        };
        match backup_result {
            Ok(()) => {
                self.backup_done = true;
                true
            }
            Err(e) => {
                self.set_error(format!(
                    "Backup failed; nothing was saved: {}",
                    friendly_error(&e)
                ));
                false
            }
        }
    }

    pub fn default_export_name(&self) -> String {
        let title = self
            .selected_session
            .as_ref()
            .and_then(|id| self.sessions.iter().find(|session| &session.id == id))
            .map(|session| session.title.trim())
            .filter(|title| !title.is_empty())
            .unwrap_or("opencode-session");
        let mut safe = String::new();
        for ch in title.chars() {
            if ch.is_alphanumeric() || ch == '-' || ch == '_' {
                safe.push(ch);
            } else if ch.is_whitespace() {
                safe.push('-');
            }
        }
        let safe = safe.trim_matches('-');
        let safe: String = if safe.is_empty() {
            "opencode-session".to_string()
        } else {
            safe.chars().take(60).collect()
        };
        format!(
            "{safe}-{}.json",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        )
    }

    pub(crate) fn tail_size(&self, index: usize) -> usize {
        let chat = |m: &MessageItem| matches!(m.role.as_str(), "user" | "assistant");
        if !self.messages.get(index).is_some_and(chat) {
            return 0;
        }
        self.messages[index..].iter().filter(|m| chat(m)).count()
    }

    pub(crate) fn cut_tail(&mut self, index: usize, path: &Path) -> bool {
        if self.save_pending() {
            return false;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return false;
        }
        let count = self.tail_size(index);
        let Some(id) = self.selected_session.clone() else {
            return false;
        };
        if count == 0 || !self.ensure_backup() {
            return false;
        }
        let Some(conn) = self.conn.as_ref() else {
            return false;
        };
        if let Err(e) = crate::transfer::cut_tail_json(
            conn,
            &id,
            &self.messages[index..],
            path,
            self.loaded_version,
        ) {
            self.set_error(format!("Messages were not deleted: {e}"));
            return false;
        }
        self.tail_count = count;
        self.editing = None;
        self.reload_sessions();
        self.select_session(&id);
        self.set_status(format!(
            "Exported and deleted {count} messages: {}",
            path.display()
        ));
        true
    }

    pub fn export_selected_to(&mut self, path: &Path) -> bool {
        self.export_to(path, None)
    }

    pub fn export_to(&mut self, path: &Path, count: Option<usize>) -> bool {
        if self.save_pending() {
            return false;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return false;
        }
        let Some(session_id) = self.selected_session.clone() else {
            self.set_error("Select a session first.");
            return false;
        };
        let result = match (self.conn.as_ref(), count) {
            (Some(conn), Some(n)) => export_tail_json(conn, &session_id, n),
            (Some(conn), None) => export_session_json(conn, &session_id),
            (None, _) => {
                self.set_error("No database connection.");
                return false;
            }
        };
        let exported = match result {
            Ok(value) => value,
            Err(message) => {
                self.set_error(format!("Could not export: {message}"));
                return false;
            }
        };
        let json = match serde_json::to_string_pretty(&exported) {
            Ok(json) => json,
            Err(e) => {
                self.set_error(format!("Could not export: {e}"));
                return false;
            }
        };
        if let Err(e) = std::fs::write(path, json) {
            self.set_error(format!("Could not write file: {e}"));
            return false;
        }
        self.set_status(format!("Exported: {}", path.display()));
        true
    }

    pub fn import_from_path(&mut self, path: &Path) -> bool {
        self.import_file(path, false)
    }

    pub fn import_file(&mut self, path: &Path, append: bool) -> bool {
        if self.save_pending() {
            return false;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return false;
        }
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) => {
                self.set_error(format!("Could not read file: {e}"));
                return false;
            }
        };
        let payload: Value = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(e) => {
                self.set_error(format!("Invalid JSON file: {e}"));
                return false;
            }
        };
        if append != (payload["format"] == TAIL_FORMAT) {
            self.set_error(if append {
                "Select a recent-messages file."
            } else {
                "For this file, select a target session and use Append to end."
            });
            return false;
        }
        let target = if append {
            self.selected_session.clone()
        } else {
            None
        };
        if append && target.is_none() {
            self.set_error("Select a target session first.");
            return false;
        }
        if !self.ensure_backup() {
            return false;
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let result = match (self.conn.as_ref(), target) {
            (Some(conn), Some(id)) => append_tail_json(conn, &id, &payload, now_ms),
            (Some(conn), None) => import_session_json(conn, &payload, now_ms),
            (None, _) => {
                self.set_error("No database connection.");
                return false;
            }
        };
        match result {
            Ok(imported) => {
                self.editing = None;
                self.reload_sessions();
                self.select_session(&imported.session_id);
                if append {
                    self.tail_count = imported.message_count;
                    self.set_status(format!(
                        "Appended {} messages to the session: {}",
                        imported.message_count, imported.title
                    ));
                    return true;
                }
                self.set_status(format!(
                    "Imported: {} ({} messages, new session {})",
                    imported.title, imported.message_count, imported.session_id
                ));
                true
            }
            Err(message) => {
                self.set_error(format!("Could not import: {message}"));
                false
            }
        }
    }

    #[cfg(test)]
    pub fn save_edit(&mut self, now_ms: i64) -> bool {
        let Some(edit) = self.editing.clone() else {
            return false;
        };
        let update_result = match self.conn.as_ref() {
            Some(conn) => {
                update_text_with_undo(conn, &self.db_path, &edit.target, &edit.buffer, now_ms)
            }
            None => {
                self.set_error("No database connection.");
                return false;
            }
        };
        match update_result {
            Ok(_) => {
                self.finish_saved(&edit.label, &edit.target, &edit.buffer);
                true
            }
            Err(e) => {
                self.set_error(format!("Could not save: {}", friendly_error(&e)));
                false
            }
        }
    }

    fn finish_saved(&mut self, label: &str, target: &TextTarget, new_text: &str) {
        self.editing = None;
        self.apply_saved_edit_to_memory(target, new_text);
        self.set_status(format!("Saved: {label}"));
    }

    fn apply_saved_edit_to_memory(&mut self, target: &TextTarget, new_text: &str) {
        self.matches = None;
        match target {
            TextTarget::UserMessage { message_id } => {
                if let Some(msg) = self.messages.iter_mut().find(|msg| &msg.id == message_id) {
                    if let Some(part) = msg.parts.iter_mut().find(|part| part.editable) {
                        part.text = new_text.to_string();
                    }
                }
            }
            TextTarget::AssistantPart {
                message_id,
                ordinal,
            } => {
                if let Some(msg) = self.messages.iter_mut().find(|msg| &msg.id == message_id) {
                    if let Some(part) = msg
                        .parts
                        .iter_mut()
                        .find(|part| part.ordinal == *ordinal && part.editable)
                    {
                        part.text = new_text.to_string();
                    }
                }
            }
            TextTarget::CompactionSummary { message_id } => {
                if let Some(msg) = self.messages.iter_mut().find(|msg| &msg.id == message_id) {
                    if let Some(part) = msg.parts.iter_mut().find(|part| part.kind == "summary") {
                        part.text = new_text.to_string();
                    }
                }
            }
        }
    }

    pub fn start_save(&mut self, now_ms: i64, ctx: egui::Context) {
        if self.pending_save.is_some() {
            self.set_error("Saving is in progress; please wait.");
            return;
        }
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let (label, target, buffer) =
            (edit.label.clone(), edit.target.clone(), edit.buffer.clone());
        let db_path = self.db_path.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let conn = crate::db::open_db(&db_path).map_err(|e| friendly_error(&e))?;
                update_text_with_undo(&conn, &db_path, &target, &buffer, now_ms)
                    .map_err(|e| format!("Could not save: {}", friendly_error(&e)))?;
                Ok(())
            })();
            let _ = sender.send(SaveOutcome {
                label,
                target,
                new_text: buffer,
                result,
            });
            ctx.request_repaint();
        });
        self.pending_save = Some(receiver);
        self.set_status("Saving...");
    }

    pub fn open_ai_for(&mut self, target: &TextTarget) {
        if self.save_pending() {
            return;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return;
        }
        if self.ai.has_active_apply() {
            self.set_error("OpenCode is applying changes; please wait.");
            return;
        }
        let Some(id) = self.selected_session.clone() else {
            self.set_error("Select a session first.");
            return;
        };
        self.editing = None;
        self.ai.open_for(&id, &self.messages, target);
    }

    pub fn poll_ai(&mut self, ctx: &egui::Context) {
        let can_apply = self.editing.is_none() && self.pending_save.is_none() && !self.loading();
        let tick = self.ai.tick(&self.db_path, ctx, can_apply);
        for job in tick.applied {
            if self.selected_session.as_deref() == Some(job.session_id.as_str()) {
                if self.loading() {
                    // An active write may have completed after the reader took its snapshot.
                    self.message_scroll_generation = self.message_scroll_generation.wrapping_add(1);
                    continue;
                }
                for edit in &job.edits {
                    self.apply_saved_edit_to_memory(&edit.target, &edit.new_text);
                }
                self.heights.clear();
                if self.ai.visible
                    && let Some(id) = self.selected_session.as_deref()
                {
                    self.ai.load_targets(id, &self.messages);
                }
                self.set_status(format!(
                    "OpenCode updated {} text(s) (undo record saved).",
                    job.edits.len()
                ));
            } else {
                self.set_status(format!(
                    "OpenCode updated {} text(s) in another session.",
                    job.edits.len()
                ));
            }
        }
    }

    pub fn poll_save(&mut self) {
        let outcome = match self.pending_save.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.pending_save = None;
                    self.set_error("Saving ended unexpectedly.");
                    return;
                }
            },
            None => return,
        };
        self.pending_save = None;
        match outcome.result {
            Ok(()) => {
                self.finish_saved(&outcome.label, &outcome.target, &outcome.new_text);
            }
            Err(message) => self.set_error(message),
        }
    }
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        crate::ui::draw(self, ui);
    }
}

pub(crate) fn format_ms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "-".to_string())
}

pub(crate) fn role_label(role: &str) -> &str {
    match role {
        "user" => "User",
        "assistant" => "Assistant",
        "system" => "System",
        "synthetic" => "Synthetic",
        "compaction" => "Compaction summary",
        "idle" => "Status",
        other => other,
    }
}

pub(crate) fn kind_label(kind: &str) -> &str {
    match kind {
        "text" => "Text",
        "reasoning" => "Reasoning",
        "tool" => "Tool",
        "summary" => "Summary",
        "idle" => "Status",
        other => other,
    }
}

pub(crate) fn target_desc(target: &TextTarget) -> String {
    match target {
        TextTarget::UserMessage { .. } => "User message".to_string(),
        TextTarget::AssistantPart { ordinal, .. } => {
            format!("Assistant text (part {ordinal})")
        }
        TextTarget::CompactionSummary { .. } => "Compaction summary".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDb, add_project, add_session, full_fixture};
    use rusqlite::params;
    use tempfile::TempDir;

    struct Fixture {
        dir: TempDir,
        path: PathBuf,
        conn: Connection,
    }

    fn fixture() -> Fixture {
        let TestDb { _dir, path, conn } = full_fixture();
        add_project(&conn, "p1", "C:/x");
        add_session(&conn, "s1", "p1", "Deneme", "C:/x", 10);
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES ('u1', 's1', 'user', 1, 0, 0, ?1)",
            params![r#"{"time":{"created":1000},"text":"eski","files":[]}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES ('a1', 's1', 'assistant', 2, 0, 0, ?1)",
            params![r#"{"time":{"created":2000},"content":[]}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, time_created, time_updated, data) \
             VALUES ('a1', 's1', 0, 'reasoning', 0, 0, ?1)",
            params![r#"{"type":"reasoning","text":"düşünce"}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, time_created, time_updated, data) \
             VALUES ('a1', 's1', 1, 'text', 0, 0, ?1)",
            params![r#"{"type":"text","text":"yanıt"}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, time_created, time_updated, data) \
             VALUES ('a1', 's1', 2, 'tool', 0, 0, ?1)",
            params![r#"{"type":"tool","name":"shell","state":{"status":"completed"}}"#],
        )
        .unwrap();
        Fixture {
            dir: _dir,
            path,
            conn,
        }
    }

    #[test]
    fn tail_round_trip() {
        let f = fixture();
        let path = f.path.with_extension("json");
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        assert!(app.export_to(&path, Some(1)));
        let payload: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(payload["messages"].as_array().unwrap().len(), 1);
        assert!(payload["messages"][0].get("id").is_none());
        assert!(payload.get("info").is_none());
        assert!(!app.import_from_path(&path));
        for size in [3, 4] {
            assert!(app.import_file(&path, true));
            assert_eq!(app.tail_count, 1);
            assert_eq!(app.messages.len(), size);
            assert_eq!(app.messages[size - 1].parts, app.messages[1].parts);
            assert_ne!(app.messages[size - 1].id, app.messages[size - 2].id);
            assert_eq!(app.messages[size - 1].seq, size as i64);
            assert!(app.pending_scroll_to_bottom);
        }
    }

    #[test]
    fn tail_cut_includes_selected_and_filtered_replies_and_restores_parts() {
        let f = fixture();
        let path = f.dir.path().join("cut.json");
        f.conn
            .execute_batch("INSERT INTO session_message VALUES ('sys','s1','system',3,0,0,'{}')")
            .unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.message_search = "eski".into();
        assert_eq!(app.tail_size(0), 2);
        assert_eq!(app.tail_size(2), 0);
        assert!(app.cut_tail(0, &path), "{}", app.status);
        assert!(app.backup_done);
        assert_eq!(app.tail_count, 2);
        assert_eq!(app.messages.len(), 1);
        assert_eq!(app.messages[0].id, "sys");
        app.tail_count = 99;
        assert!(app.import_file(&path, true));
        assert_eq!(app.tail_count, 2);
        assert_eq!(app.messages[1].parts[0].text, "eski");
        assert_eq!(app.messages[2].parts.len(), 3);
    }

    #[test]
    fn tail_cut_keeps_prior_messages_and_refuses_overwrite() {
        let f = fixture();
        let path = f.dir.path().join("cut.json");
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        std::fs::write(&path, "protected").unwrap();
        assert!(!app.cut_tail(1, &path));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "protected");
        assert!(app.cut_tail(1, &path.with_file_name("new.json")));
        assert_eq!(app.messages.len(), 1);
        assert_eq!(app.messages[0].id, "u1");
    }

    #[test]
    fn tail_cut_rejects_changed_selection_corruption_and_rolls_back_sql_errors() {
        for sql in [
            "INSERT INTO session_message VALUES ('new','s1','user',3,0,0,'{\"text\":\"new\"}')",
            "UPDATE session_part SET data='broken' WHERE ordinal=0",
            "CREATE TRIGGER fail BEFORE DELETE ON session_message BEGIN SELECT RAISE(ABORT,'no'); END",
        ] {
            let f = fixture();
            let mut app = EditorApp::new(f.conn, f.path);
            app.select_session("s1");
            app.conn.as_ref().unwrap().execute_batch(sql).unwrap();
            assert!(!app.cut_tail(0, &f.dir.path().join("cut.json")));
            let db = app.conn.as_ref().unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM session_part", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                3
            );
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM session_message WHERE id IN ('u1','a1')",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
                2
            );
        }
    }

    #[test]
    fn tail_cut_blocks_external_tool_output_change() {
        let f = fixture();
        let other = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        other.execute_batch("UPDATE session_part SET data=json_set(data,'$.state.output','changed') WHERE ordinal=2").unwrap();
        assert!(!app.cut_tail(1, &f.dir.path().join("cut.json")));
    }

    #[test]
    fn tail_cut_blocks_inconsistent_part_type() {
        let f = fixture();
        f.conn
            .execute_batch(
                "UPDATE session_part SET data=json_set(data,'$.type','tool') WHERE ordinal=1",
            )
            .unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        assert!(!app.cut_tail(1, &f.dir.path().join("cut.json")));
    }

    #[test]
    fn tail_action_appears_on_card_hover() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let ctx = egui::Context::default();
        let mut pointer = None;
        for frame in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1500., 900.),
                )),
                events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| crate::ui::draw(&mut app, ui));
            out.textures_delta.clear();
            let text_pos = |s: &str| {
                out.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == s => {
                        Some(t.pos + egui::vec2(3., 3.))
                    }
                    _ => None,
                })
            };
            if frame == 1 {
                assert!(text_pos("Export and delete from here").is_none());
                pointer = Some(text_pos("eski").unwrap());
            }
            if frame == 3 {
                assert!(text_pos("Export and delete from here").is_some());
            }
        }
    }

    #[test]
    fn ai_panel_renders_inside_the_app() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.open_ai_for(&TextTarget::UserMessage {
            message_id: "u1".into(),
        });
        app.ai.models_error = Some("test modu".into());
        app.ai.selected_model = Some(crate::ai::ModelChoice {
            provider_id: "p".into(),
            model_id: "m".into(),
            name: "Deneme Modeli".into(),
        });
        app.ai.instruction = "kısalt".into();
        assert!(app.ai.visible);
        assert_eq!(app.ai.selected_count(), 1);
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1500., 900.),
                )),
                ..Default::default()
            },
            |ui| crate::ui::draw(&mut app, ui),
        );
        out.textures_delta.clear();
        let labels: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    Some(t.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(
            labels.contains(&"Edit with OpenCode"),
            "AI panel missing: {labels:?}"
        );
        assert!(labels.iter().any(|l| l.contains("1 selected")));
        assert!(labels.contains(&"Compose"));
        assert!(labels.contains(&"Queue"));
        assert!(labels.contains(&"Model"));
        assert!(labels.contains(&"Texts to edit"));
        assert!(!labels.contains(&"Clear finished"));
    }

    #[test]
    fn background_session_open_discards_stale_results_and_guards_edits() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Second", "C:/y", 20);
        let mut app = EditorApp::new(f.conn, f.path);
        let ctx = egui::Context::default();
        app.open_session("s1", &ctx);
        app.open_session("s2", &ctx);
        assert!(app.loading());
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while app.loading() {
            assert!(std::time::Instant::now() < limit);
            app.poll_load(&ctx);
            assert!(app.messages.is_empty());
            std::thread::yield_now();
        }
        assert_eq!(app.selected_session.as_deref(), Some("s2"));
        assert!(!app.status_is_error);
        app.open_session("s1", &ctx);
        while app.loading() {
            assert!(std::time::Instant::now() < limit);
            app.poll_load(&ctx);
            std::thread::yield_now();
        }
        assert_eq!(app.messages.len(), 2);
        assert!(app.pending_scroll_to_bottom);
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "draft".into();
        app.open_session("s2", &ctx);
        assert!(!app.loading());
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert!(app.has_unsaved_changes());
    }

    #[test]
    fn welcome_and_queue_keep_actions_in_context() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let render = |app: &mut EditorApp| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    ..Default::default()
                },
                |ui| crate::ui::draw(app, ui),
            );
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape {
                        Some(t.galley.text().to_owned())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert!(render(&mut app).iter().any(|s| s == "Open latest session"));
        app.select_session("s1");
        app.ai.visible = true;
        app.ai.queue_visible = true;
        let labels = render(&mut app);
        assert!(labels.iter().any(|s| s == "Jobs"));
        assert!(!labels.iter().any(|s| s == "Instruction" || s == "Sessions"));
    }

    #[test]
    fn session_filter_cache_refreshes_after_reload() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.search = "Deneme".into();
        let first = app.session_indices();
        assert_eq!(first.len(), 1);
        assert!(std::sync::Arc::ptr_eq(&first, &app.session_indices()));
        add_session(
            app.conn.as_ref().unwrap(),
            "s2",
            "p1",
            "Deneme 2",
            "C:/y",
            20,
        );
        app.reload_sessions();
        assert_eq!(app.session_indices().len(), 2);
        app.search = "s2".into();
        assert_eq!(app.session_indices().len(), 1);
    }

    #[test]
    fn ai_workspace_switches_and_releases_hidden_targets() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        assert!(app.ai.targets.is_empty());
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        app.open_ai_for(&target);
        assert_eq!(app.ai.selected_char_count(), 4);
        app.ai.toggle_all_targets(true);
        assert_eq!(app.ai.selected_char_count(), 16);
        app.ai.select_target(0, false);
        assert_eq!(app.ai.selected_char_count(), 12);
        app.begin_edit(target, "eski".into(), "User".into());
        assert!(!app.ai.visible && app.ai.targets.is_empty());
        assert!(app.editing.is_some());
    }

    #[test]
    fn reading_workspace_hides_secondary_controls() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        for width in [800., 1200., 1600.] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 720.),
                    )),
                    ..Default::default()
                },
                |ui| crate::ui::draw(&mut app, ui),
            );
            out.textures_delta.clear();
            let labels: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape {
                        Some(t.galley.text())
                    } else {
                        None
                    }
                })
                .collect();
            assert!(!labels.contains(&"Edit Text"));
            assert!(!labels.contains(&"Append to end"));
            assert!(labels.contains(&"Transfer"));
            assert!(labels.contains(&"Messages"));
        }
    }

    #[test]
    fn grouped_thinking() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let mut step = app.messages[1].clone();
        step.parts.truncate(1);
        for i in 0..10 {
            step.id = format!("step{i}");
            app.messages.insert(1, step.clone());
        }
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1500., 900.),
                )),
                ..Default::default()
            },
            |ui| crate::ui::draw(&mut app, ui),
        );
        out.textures_delta.clear();
        let labels: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    Some(t.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(labels.contains(&"Thinking and steps · 11"));
        assert!(labels.contains(&"yanıt"));
        assert!(!labels.contains(&"düşünce"));
    }

    #[test]
    fn long_history() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let mut msg = app.messages[0].clone();
        msg.parts[0].text = "Merhaba dünya. ".repeat(50);
        app.messages = (0..1000)
            .map(|i| {
                msg.id = format!("msg_{i}");
                msg.clone()
            })
            .collect();
        app.messages[999].parts[0].text = "SON_MESAJ".into();
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let mut shapes = 0;
        for frame in 0..8 {
            let start = std::time::Instant::now();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1500., 900.),
                )),
                ..Default::default()
            };
            let mut input = input;
            if frame >= 5 {
                input
                    .events
                    .push(egui::Event::PointerMoved(egui::pos2(620., 460.)));
                input.events.push(egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., 300.),
                    modifiers: Default::default(),
                });
            }
            let mut out = ctx.run_ui(input, |ui| crate::ui::draw(&mut app, ui));
            out.textures_delta.clear();
            let last_visible=out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="SON_MESAJ" && s.clip_rect.contains(t.pos)));
            if frame == 4 {
                assert!(last_visible, "newest message should be visible");
            }
            if frame == 7 {
                assert!(!last_visible, "scrolling up must leave bottom");
            }
            shapes = out.shapes.len();
            eprintln!("frame {:?}, shapes {shapes}", start.elapsed());
        }
        assert!(shapes < 800);
    }

    #[test]
    fn begin_edit_and_cancel_manage_buffer() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());

        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );

        let edit = app.editing.as_ref().unwrap();
        assert_eq!(edit.buffer, "eski");
        assert_eq!(edit.original, "eski");
        assert_eq!(edit.label, "User");
        app.editing.as_mut().unwrap().buffer = "değişti".into();
        app.cancel_edit();
        assert!(app.editing.is_none());
    }

    #[test]
    fn select_session_loads_messages_and_empty_session_is_safe() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Boş", "C:/y", 5);
        let mut app = EditorApp::new(f.conn, f.path.clone());

        app.select_session("s1");
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.messages.len(), 2);
        assert_eq!(app.messages[0].parts[0].text, "eski");
        assert_eq!(app.messages[1].parts[1].text, "yanıt");

        app.select_session("s2");
        assert_eq!(app.selected_session.as_deref(), Some("s2"));
        assert!(app.messages.is_empty());

        app.select_session("olmayan");
        assert!(app.messages.is_empty());
    }

    #[test]
    fn save_edit_success_updates_messages_and_writes_undo_log() {
        let f = fixture();
        let path = f.path.clone();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni metin".into();

        let saved = app.save_edit(12345);

        assert!(saved);
        assert!(app.editing.is_none());
        assert!(!app.status_is_error, "status: {}", app.status);
        assert!(app.status.contains("Saved"), "status: {}", app.status);
        assert_eq!(app.messages[0].parts[0].text, "yeni metin");
        let undo_path = f.dir.path().join("opencode.db.undo.jsonl");
        let undo = std::fs::read_to_string(&undo_path).unwrap();
        assert!(undo.contains("\"old_value\":\"eski\""), "undo: {undo}");
        assert!(undo.contains("\"id\":\"u1\""), "undo: {undo}");
        let conn = Connection::open(&path).unwrap();
        let messages = load_messages(&conn, "s1").unwrap();
        assert_eq!(messages[0].parts[0].text, "yeni metin");
    }

    #[test]
    fn save_reasoning_edit_reloads_messages_and_persists() {
        let f = fixture();
        let path = f.path.clone();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        app.begin_edit(
            TextTarget::AssistantPart {
                message_id: "a1".into(),
                ordinal: 0,
            },
            "düşünce".into(),
            "Assistant".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni düşünce".into();

        let saved = app.save_edit(23456);

        assert!(saved);
        assert!(app.editing.is_none());
        assert!(!app.status_is_error, "status: {}", app.status);
        assert_eq!(app.messages[1].parts[0].text, "yeni düşünce");
        let conn = Connection::open(&path).unwrap();
        let messages = load_messages(&conn, "s1").unwrap();
        assert_eq!(messages[1].parts[0].kind, "reasoning");
        assert_eq!(messages[1].parts[0].text, "yeni düşünce");
        assert_eq!(messages[1].parts[1].text, "yanıt");
    }

    #[test]
    fn save_compaction_summary_edit_reloads_and_persists() {
        let f = fixture();
        let path = f.path.clone();
        f.conn
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
                 VALUES ('c1', 's1', 'compaction', 3, 0, 0, ?1)",
                params![r#"{"time":{"created":3000},"summary":"eski özet","status":"completed"}"#],
            )
            .unwrap();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        assert_eq!(app.messages[2].role, "compaction");
        assert!(app.messages[2].parts[0].editable);
        app.begin_edit(
            TextTarget::CompactionSummary {
                message_id: "c1".into(),
            },
            "eski özet".into(),
            "Compaction summary".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni özet metni".into();

        let saved = app.save_edit(98765);

        assert!(saved);
        assert!(app.editing.is_none());
        assert!(!app.status_is_error, "status: {}", app.status);
        assert_eq!(app.messages[2].parts[0].text, "yeni özet metni");
        let conn = Connection::open(&path).unwrap();
        let messages = load_messages(&conn, "s1").unwrap();
        assert_eq!(messages[2].role, "compaction");
        assert_eq!(messages[2].parts[0].text, "yeni özet metni");
    }

    #[test]
    fn save_edit_failure_keeps_buffer_and_sets_error() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");
        assert!(!app.messages[1].parts[2].editable);
        assert_eq!(app.messages[1].parts.len(), 3);
        let tool_text = app.messages[1].parts[2].text.clone();
        app.begin_edit(
            TextTarget::AssistantPart {
                message_id: "a1".into(),
                ordinal: 2,
            },
            tool_text.clone(),
            "Assistant".into(),
        );
        app.editing.as_mut().unwrap().buffer = "değiştirilmiş araç çıktısı".into();

        let saved = app.save_edit(1);

        assert!(!saved);
        assert!(app.status_is_error);
        assert!(
            app.status.contains("cannot be edited"),
            "status: {}",
            app.status
        );
        let edit = app.editing.as_ref().unwrap();
        assert_eq!(edit.buffer, "değiştirilmiş araç çıktısı");
        assert_eq!(app.messages[1].parts[2].text, tool_text);
    }

    #[test]
    fn dirty_edit_blocks_session_switch_new_edit_and_refresh() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Diğer", "C:/y", 5);
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");
        let user_target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        app.begin_edit(user_target.clone(), "eski".into(), "User".into());
        app.editing.as_mut().unwrap().buffer = "değişti".into();
        assert!(app.has_unsaved_changes());

        app.select_session("s2");
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.editing.as_ref().unwrap().buffer, "değişti");
        assert!(
            app.status.contains("unsaved changes"),
            "status: {}",
            app.status
        );

        app.begin_edit(
            TextTarget::AssistantPart {
                message_id: "a1".into(),
                ordinal: 0,
            },
            "düşünce".into(),
            "Assistant".into(),
        );
        assert_eq!(app.editing.as_ref().unwrap().target, user_target);
        assert_eq!(app.editing.as_ref().unwrap().buffer, "değişti");

        app.refresh();
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.editing.as_ref().unwrap().buffer, "değişti");
        assert!(
            app.status.contains("unsaved changes"),
            "status: {}",
            app.status
        );

        app.cancel_edit();
        assert!(!app.has_unsaved_changes());
        app.select_session("s2");
        assert_eq!(app.selected_session.as_deref(), Some("s2"));
        assert!(app.editing.is_none());
    }

    #[test]
    fn selecting_session_requests_fresh_scroll_to_bottom() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Diğer", "C:/y", 5);
        let mut app = EditorApp::new(f.conn, f.path.clone());

        app.select_session("s1");
        let after_first = app.message_scroll_generation;
        assert!(app.pending_scroll_to_bottom);
        app.pending_scroll_to_bottom = false;
        app.select_session("s2");
        let after_second = app.message_scroll_generation;

        assert!(after_second > after_first);
        assert!(app.pending_scroll_to_bottom);
    }

    #[test]
    fn clean_edit_allows_session_switch() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Diğer", "C:/y", 5);
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        assert!(!app.has_unsaved_changes());

        app.select_session("s2");

        assert_eq!(app.selected_session.as_deref(), Some("s2"));
        assert!(app.editing.is_none());
    }

    #[test]
    fn async_save_updates_messages_and_writes_undo_log() {
        let f = fixture();
        let path = f.path.clone();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "asenkron yeni".into();

        let ctx = egui::Context::default();
        app.start_save(54321, ctx.clone());
        let started = std::time::Instant::now();
        while app.pending_save.is_some() && started.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.poll_save();
        }
        assert!(app.pending_save.is_none(), "async save tamamlanmadı");
        assert!(app.editing.is_none());
        assert!(!app.status_is_error, "status: {}", app.status);
        assert_eq!(app.messages[0].parts[0].text, "asenkron yeni");
        let undo_path = f.dir.path().join("opencode.db.undo.jsonl");
        let undo = std::fs::read_to_string(&undo_path).unwrap();
        assert!(undo.contains("\"old_value\":\"eski\""), "undo: {undo}");
        let conn = Connection::open(&path).unwrap();
        let messages = load_messages(&conn, "s1").unwrap();
        assert_eq!(messages[0].parts[0].text, "asenkron yeni");
    }

    #[test]
    fn save_edit_locked_database_keeps_buffer_and_reports_busy() {
        let f = fixture();
        f.conn
            .busy_timeout(std::time::Duration::from_millis(100))
            .unwrap();
        let path = f.path.clone();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        let locker = Connection::open(&path).unwrap();
        locker
            .execute_batch(
                "BEGIN IMMEDIATE; UPDATE session_message SET data = data WHERE id = 'u1';",
            )
            .unwrap();
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni".into();

        let saved = app.save_edit(1);

        assert!(!saved);
        assert!(app.status_is_error);
        assert!(app.status.contains("busy"), "status: {}", app.status);
        assert_eq!(app.editing.as_ref().unwrap().buffer, "yeni");
        locker.execute_batch("ROLLBACK;").unwrap();
        app.cancel_edit();
        let conn = Connection::open(&path).unwrap();
        let messages = load_messages(&conn, "s1").unwrap();
        assert_eq!(messages[0].parts[0].text, "eski");
    }

    #[test]
    fn export_and_import_roundtrip_creates_new_session_with_edits() {
        let f = fixture();
        let export_path = f.dir.path().join("oturum.json");
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");

        assert!(app.export_selected_to(&export_path));
        assert!(app.status.contains("Exported"), "status: {}", app.status);
        let raw = std::fs::read_to_string(&export_path).unwrap();
        let mut payload: Value = serde_json::from_str(&raw).unwrap();
        payload["messages"][0]["text"] = serde_json::json!("dosyadan düzenlenmiş metin");
        payload["messages"][1]["content"][0]["text"] = serde_json::json!("yeni düşünce");
        std::fs::write(
            &export_path,
            serde_json::to_string_pretty(&payload).unwrap(),
        )
        .unwrap();

        assert!(app.import_from_path(&export_path));

        let new_id = app.selected_session.clone().unwrap();
        assert_ne!(new_id, "s1");
        assert!(new_id.starts_with("ses_"));
        assert_eq!(app.sessions.len(), 2);
        assert!(app.status.contains("Imported"), "status: {}", app.status);
        assert!(!app.status_is_error, "status: {}", app.status);
        assert_eq!(app.messages.len(), 2);
        assert_eq!(app.messages[0].parts[0].text, "dosyadan düzenlenmiş metin");
        assert_eq!(app.messages[1].parts[0].text, "yeni düşünce");
        assert!(app.backup_done);
        let has_backup = std::fs::read_dir(f.dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("opencode.db.bak-")
            });
        assert!(has_backup, "yedek dosyası oluşmadı");
        let conn = Connection::open(&f.path).unwrap();
        let original = load_messages(&conn, "s1").unwrap();
        assert_eq!(original[0].parts[0].text, "eski");
        assert_eq!(original[1].parts[0].text, "düşünce");
    }

    #[test]
    fn transfer_methods_block_on_dirty_edit_and_invalid_files() {
        let f = fixture();
        let path = f.dir.path().join("x.json");
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "değişti".into();

        assert!(!app.export_selected_to(&path));
        assert!(!path.exists());
        assert!(
            app.status.contains("unsaved changes"),
            "status: {}",
            app.status
        );
        assert!(!app.import_from_path(&path));
        assert!(
            app.status.contains("unsaved changes"),
            "status: {}",
            app.status
        );

        app.cancel_edit();
        let missing = f.dir.path().join("yok.json");
        assert!(!app.import_from_path(&missing));
        assert!(
            app.status.contains("Could not read file"),
            "status: {}",
            app.status
        );
        let bad = f.dir.path().join("bozuk.json");
        std::fs::write(&bad, "{bozuk").unwrap();
        assert!(!app.import_from_path(&bad));
        assert!(
            app.status.contains("Invalid JSON"),
            "status: {}",
            app.status
        );
        let sessions: i64 = app
            .conn
            .as_ref()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM session_v2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sessions, 1);
    }

    #[test]
    fn default_export_name_is_sanitized() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");

        let name = app.default_export_name();

        assert!(name.starts_with("Deneme-"), "name: {name}");
        assert!(name.ends_with(".json"), "name: {name}");
        assert!(
            name.chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        );
    }

    #[test]
    fn filtered_messages_matches_text_id_and_turkish() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");

        let ordered = app.filtered_messages();
        assert_eq!(ordered.len(), 2);
        assert_eq!(ordered[0].id, "u1");
        assert_eq!(ordered[1].id, "a1");
        app.message_search = "düşünce".into();
        let matches = app.filtered_messages();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, "a1");
        app.message_search = "U1".into();
        let matches = app.filtered_messages();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, "u1");
        app.message_search = "YANIT".into();
        assert_eq!(app.filtered_messages().len(), 1);
        app.message_search = "eşleşmeyen".into();
        assert!(app.filtered_messages().is_empty());
    }

    #[test]
    fn with_error_exposes_startup_error_and_refuses_save() {
        let mut app =
            EditorApp::with_error(PathBuf::from("C:/x/opencode.db"), "veritabanı yok".into());

        assert_eq!(app.startup_error.as_deref(), Some("veritabanı yok"));
        assert!(app.conn.is_none());
        assert!(!app.save_edit(1));
    }
}
