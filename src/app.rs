use crate::db::{fold_turkish, friendly_error, list_sessions, load_messages, save_draft};
use crate::files::{FileTask, Outcome};
use crate::model::{MessageItem, PartItem, SessionSummary, TextTarget};
use crate::sync::{Command, Event, LiveSync, Snapshot};
use eframe::egui;
use rusqlite::Connection;
#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Debug, Clone)]
pub enum Confirm {
    DeleteSessions(Vec<String>),
    DeleteBackup(PathBuf),
    DeleteAllBackups,
    CutTail(usize),
    DeleteMessage(String),
    RestartOpenCode,
}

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

struct FileResult {
    conn: Connection,
    outcome: Result<Outcome, String>,
    backup: Option<PathBuf>,
}

pub struct EditorApp {
    pub dialog: Option<crate::library::Dialog>,
    pub confirm: Option<Confirm>,
    live: Option<LiveSync>,
    revision: u64,
    sync_inflight: Option<u64>,
    pub sync_ready: bool,
    pub sync_error: Option<String>,
    pub draft_conflict: bool,
    pub theme_path: Option<PathBuf>,
    pending_load: Option<PendingLoad>,
    pub conn: Option<Connection>,
    pub db_path: PathBuf,
    pub sessions: Vec<SessionSummary>,
    pub search: String,
    pub selected_session: Option<String>,
    pub session_selection: Vec<String>,
    pub messages: Vec<MessageItem>,
    pub editing: Option<EditState>,
    pub edit_generation: u64,
    pub message_search: String,
    pub search_hits: Vec<usize>,
    pub search_current: usize,
    pub pending_scroll_message: Option<String>,
    pub status: String,
    pub status_is_error: bool,
    pub last_backup: Option<PathBuf>,
    pub backup_enabled: bool,
    file_result: Option<Receiver<FileResult>>,
    pub confirm_close: bool,
    pub allow_close: bool,
    pub startup_error: Option<String>,
    pub show_about: bool,
    pub show_details: bool,
    pub title_buffer: String,
    pub backup_keep: usize,
    pub sidebar_backups: bool,
    pub renderer: String,
    pub icon: Option<egui::TextureHandle>,
    pub(crate) message_scroll_generation: u64,
    pub(crate) pending_scroll_to_bottom: bool,
    pub(crate) tail_count: usize,
    loaded_version: Option<i64>,
    pub(crate) heights: HeightIndex,
    matches: Option<(String, std::sync::Arc<[usize]>)>,
    session_matches: Option<(String, Arc<[usize]>)>,
    pub(crate) groups: Arc<[(usize, usize)]>,
    pending_save: Option<Receiver<SaveOutcome>>,
    pub ai: crate::ai::AiWorkspace,
}

impl EditorApp {
    pub fn new(conn: Connection, db_path: PathBuf) -> Self {
        Self::try_new(conn, db_path.clone())
            .unwrap_or_else(|error| Self::with_error(db_path, error))
    }

    fn try_new(conn: Connection, db_path: PathBuf) -> Result<Self, String> {
        conn.prepare("SELECT m.id, m.type, m.data, m.session_id, m.seq, p.ordinal, p.type, p.data, p.session_id FROM session_message m JOIN session_part p ON p.message_id=m.id LIMIT 0").map_err(|e|friendly_error(&e))?;
        let mut app = Self::empty(db_path);
        app.conn = Some(conn);
        app.try_reload_sessions()?;
        Ok(app)
    }

    pub fn recover_database(&mut self, path: PathBuf, ctx: &egui::Context) -> bool {
        if self.conn.is_some()
            || self.file_busy()
            || self.is_saving()
            || self.has_unsaved_changes()
            || self.ai.jobs.iter().any(|job| !job.is_finished())
        {
            return false;
        }
        let result = crate::db::open_db(&path)
            .map_err(|e| friendly_error(&e))
            .and_then(|conn| Self::try_new(conn, path.clone()));
        match result {
            Ok(mut app) => {
                app.renderer = std::mem::take(&mut self.renderer);
                app.icon = self.icon.take();
                app.theme_path = self.theme_path.take();
                app.start_sync(ctx);
                *self = app;
                ctx.request_repaint();
                true
            }
            Err(error) => {
                self.db_path = path;
                self.startup_error = Some(error);
                false
            }
        }
    }

    fn empty(db_path: PathBuf) -> Self {
        Self {
            dialog: None,
            confirm: None,
            live: None,
            revision: 0,
            sync_inflight: None,
            sync_ready: false,
            sync_error: None,
            draft_conflict: false,
            conn: None,
            theme_path: None,
            pending_load: None,
            db_path,
            sessions: Vec::new(),
            search: String::new(),
            selected_session: None,
            session_selection: Vec::new(),
            messages: Vec::new(),
            editing: None,
            edit_generation: 0,
            message_search: String::new(),
            search_hits: Vec::new(),
            search_current: 0,
            pending_scroll_message: None,
            status: "Ready. Select a session on the left.".to_string(),
            status_is_error: false,
            last_backup: None,
            backup_enabled: true,
            file_result: None,
            confirm_close: false,
            allow_close: false,
            startup_error: None,
            show_about: false,
            show_details: false,
            title_buffer: String::new(),
            backup_keep: 0,
            sidebar_backups: false,
            renderer: String::new(),
            icon: None,
            tail_count: 10,
            loaded_version: None,
            heights: HeightIndex::default(),
            matches: None,
            session_matches: None,
            groups: Arc::default(),
            message_scroll_generation: 0,
            pending_scroll_to_bottom: false,
            pending_save: None,
            ai: crate::ai::AiWorkspace::new(),
        }
    }

    pub fn with_error(db_path: PathBuf, message: String) -> Self {
        Self {
            status: String::new(),
            status_is_error: true,
            startup_error: Some(message),
            ..Self::empty(db_path)
        }
    }

    pub fn start_sync(&mut self, ctx: &egui::Context) {
        if self.conn.is_some() && self.live.is_none() {
            self.live = Some(LiveSync::start(self.db_path.clone(), ctx.clone()));
        }
    }

    pub fn poll_sync(&mut self) {
        if self.loading() || self.is_saving() || self.ai.has_active_apply() {
            return;
        }
        let Some(live) = &self.live else {
            return;
        };
        // A retry notification and its recovery may share a single repaint.
        loop {
            match live.events.try_recv() {
                Ok(Event::Changed) => {
                    self.sync_inflight = Some(self.revision);
                    let _ = live
                        .commands
                        .send(Command::Read(self.selected_session.clone()));
                    return;
                }
                Ok(Event::Data(snapshot)) => {
                    let current = self.sync_inflight.take() == Some(self.revision);
                    let _ = live.commands.send(Command::Applied(current));
                    if current {
                        self.install_snapshot(snapshot);
                        self.sync_error = None;
                        self.sync_ready = true;
                    }
                    return;
                }
                Ok(Event::Retry(error)) => {
                    self.sync_inflight = None;
                    self.sync_error = Some(error);
                }
                Err(TryRecvError::Disconnected) => {
                    self.live = None;
                    self.sync_inflight = None;
                    self.sync_error = Some("Reader stopped. Click Refresh to restart.".into());
                    return;
                }
                Err(TryRecvError::Empty) => return,
            }
        }
    }

    fn install_snapshot(&mut self, snapshot: Snapshot) {
        if snapshot.sessions != self.sessions {
            self.sessions = snapshot.sessions;
            self.session_matches = None;
            self.session_selection
                .retain(|id| self.sessions.iter().any(|s| &s.id == id));
        }
        let Some(id) = self.selected_session.as_deref() else {
            return;
        };
        if !self.sessions.iter().any(|s| s.id == id) {
            self.selected_session = None;
            self.show_details = false;
            self.messages.clear();
            self.matches = None;
            self.groups = Arc::default();
            self.heights.reset(0);
            self.loaded_version = None;
            self.ai.close_panel();
            if self.has_unsaved_changes() {
                self.draft_conflict = true;
            } else {
                self.editing = None;
                self.draft_conflict = false;
            }
            self.set_status("The selected session was deleted in OpenCode.");
            return;
        }
        // A display snapshot omits native/tool data. Only opening or explicitly
        // refreshing a session can advance the destructive export guard.
        if self.messages == snapshot.messages {
            return;
        }
        if let Some(edit) = self.editing.as_mut() {
            let current = Self::target_part(&snapshot.messages, &edit.target);
            if edit.buffer == edit.original {
                if let Some(part) = current {
                    if edit.original != part.text {
                        self.edit_generation = self.edit_generation.wrapping_add(1);
                    }
                    edit.buffer.clone_from(&part.text);
                    edit.original.clone_from(&part.text);
                } else {
                    self.editing = None;
                }
                self.draft_conflict = false;
            } else {
                self.draft_conflict = current.is_none_or(|part| part.text != edit.original);
            }
        }
        if self.ai.visible {
            self.ai.load_targets(id, &snapshot.messages);
        }
        // Preserve measurements above a streaming tail, including when a search is active.
        let common = self
            .messages
            .iter()
            .zip(&snapshot.messages)
            .take_while(|(a, b)| a == b)
            .count();
        let previous = self.groups.clone();
        let heights = std::mem::take(&mut self.heights);
        self.messages = snapshot.messages;
        self.matches = None;
        self.filtered_indices();
        let prefix = previous
            .iter()
            .zip(self.groups.iter())
            .take_while(|(old, new)| old == new && new.0 + new.1 <= common)
            .count();
        self.heights.reuse_prefix(&heights, prefix);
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
        self.draft_conflict = false;
        self.edit_generation = self.edit_generation.wrapping_add(1);
        self.editing = Some(EditState {
            target,
            buffer: original.clone(),
            original,
            label,
        });
    }

    fn target_part<'a>(messages: &'a [MessageItem], target: &TextTarget) -> Option<&'a PartItem> {
        let id = match target {
            TextTarget::UserMessage { message_id }
            | TextTarget::AssistantPart { message_id, .. }
            | TextTarget::CompactionSummary { message_id } => message_id,
        };
        let msg = messages.iter().find(|m| m.id == *id)?;
        msg.parts
            .iter()
            .find(|p| p.editable && Self::part_target(msg, p) == *target)
    }

    pub fn latest(&self, target: &TextTarget) -> Option<&str> {
        Self::target_part(&self.messages, target).map(|p| p.text.as_str())
    }

    pub fn keep_draft(&mut self, target: &TextTarget, reviewed: &str) -> bool {
        if !self.draft_conflict || self.is_saving() || self.latest(target) != Some(reviewed) {
            return false;
        }
        let Some(edit) = self.editing.as_mut().filter(|e| &e.target == target) else {
            return false;
        };
        edit.original = reviewed.to_owned();
        self.draft_conflict = false;
        self.set_status("Draft retained. Save will replace the version you reviewed.");
        true
    }

    pub fn restore_draft(&mut self, target: &TextTarget, text: &str) -> bool {
        if self.has_unsaved_changes() || self.is_saving() || self.draft_conflict || self.file_busy()
        {
            return false;
        }
        let Some(edit) = self.editing.as_mut().filter(|e| &e.target == target) else {
            return false;
        };
        edit.buffer = text.to_owned();
        self.edit_generation = self.edit_generation.wrapping_add(1);
        self.set_status(
            "Previous text loaded into the editor. Review it and click Save to restore.",
        );
        true
    }

    pub fn cancel_edit(&mut self) {
        if self.save_pending() {
            return;
        }
        self.editing = None;
        self.draft_conflict = false;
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
        self.revision = self.revision.wrapping_add(1);
        self.draft_conflict = false;
        self.selected_session = Some(id.to_string());
        self.show_details = false;
        self.editing = None;
        self.message_search.clear();
        self.search_hits.clear();
        self.search_current = 0;
        self.pending_scroll_message = None;
        self.message_scroll_generation = self.message_scroll_generation.wrapping_add(1);
        self.pending_scroll_to_bottom = true;
        true
    }

    #[cfg(test)]
    pub fn select_session(&mut self, id: &str) {
        if !self.begin_selection(id) {
            return;
        }
        self.session_selection.clear();
        self.session_selection.push(id.to_string());
        self.reload_messages();
    }

    pub fn loading(&self) -> bool {
        self.pending_load.is_some()
    }

    pub fn open_session(&mut self, id: &str, ctx: &egui::Context) {
        if !self.begin_selection(id) {
            return;
        }
        self.session_selection.clear();
        self.session_selection.push(id.to_string());
        self.load_selected(ctx);
    }

    fn load_selected(&mut self, ctx: &egui::Context) {
        self.ai.close_panel();
        self.messages.clear();
        self.groups = Arc::default();
        self.matches = None;
        self.heights.reset(0);
        self.set_status("");
        // Coalesce rapid selections: only the newest request follows the active read.
        if !self.loading() {
            self.start_load(ctx);
        }
    }

    pub fn toggle_session_selection(&mut self, id: &str, ctx: &egui::Context) {
        if self.save_pending() {
            return;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return;
        }
        if let Some(index) = self.session_selection.iter().position(|s| s == id) {
            self.session_selection.remove(index);
            if self.selected_session.as_deref() == Some(id) {
                if let Some(next) = self.session_selection.first().cloned() {
                    if self.begin_selection(&next) {
                        self.load_selected(ctx);
                    }
                } else {
                    self.close_selection();
                }
            }
        } else {
            self.session_selection.push(id.to_string());
            if self.begin_selection(id) {
                self.load_selected(ctx);
            } else {
                self.session_selection.pop();
            }
        }
    }

    fn close_selection(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.pending_load = None;
        self.selected_session = None;
        self.show_details = false;
        self.editing = None;
        self.draft_conflict = false;
        self.messages.clear();
        self.matches = None;
        self.groups = Arc::default();
        self.heights.reset(0);
        self.loaded_version = None;
        self.message_search.clear();
        self.search_hits.clear();
        self.search_current = 0;
        self.pending_scroll_message = None;
        self.ai.close_panel();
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
        if let Some((query, indices)) = &self.matches
            && query == trimmed
        {
            return indices.clone();
        }
        let query_changed = self.matches.as_ref().is_none_or(|(query, _)| query != trimmed);
        let q_turkish = fold_turkish(trimmed);
        let q_plain = trimmed.to_lowercase();
        let mut hits = Vec::new();
        let indices: Vec<_> = self
            .messages
            .iter()
            .enumerate()
            .filter_map(|(i, msg)| {
                if !trimmed.is_empty() {
                    let haystacks = std::iter::once(msg.id.as_str())
                        .chain(std::iter::once(role_label(&msg.role)))
                        .chain(msg.parts.iter().map(|part| part.text.as_str()));
                    let matched = haystacks.into_iter().any(|text| {
                        fold_turkish(text).contains(&q_turkish)
                            || text.to_lowercase().contains(&q_plain)
                    });
                    if !matched {
                        return None;
                    }
                    for part in &msg.parts {
                        for _ in 0..Self::search_ranges(&part.text, trimmed).len() {
                            hits.push(i);
                        }
                    }
                }
                Some(i)
            })
            .collect();
        self.groups = indices
            .chunk_by(|&a, &b| {
                b == a + 1
                    && self.messages[a].role == "assistant"
                    && self.messages[b].role == "assistant"
            })
            .map(|group| (group[0], group.len()))
            .collect();
        self.heights.reset(self.groups.len());
        self.search_hits = hits;
        if query_changed {
            self.search_current = 0;
            self.pending_scroll_message =(self.search_hits.first())
                .and_then(|&i| self.messages.get(i))
                .map(|m| m.id.clone());
        }
        self.search_current = self
            .search_current
            .min(self.search_hits.len().saturating_sub(1));
        let result: std::sync::Arc<[usize]> = indices.into();
        self.matches = Some((trimmed.into(), result.clone()));
        result
    }

    pub(crate) fn search_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
        let query = fold_turkish(query.trim());
        if query.is_empty() {
            return Vec::new();
        }
        let mut folded = String::new();
        let mut map = Vec::new();
        for (start, ch) in text.char_indices() {
            let piece: String = match ch {
                'İ' => "i".to_string(),
                'I' => "ı".to_string(),
                _ => ch.to_lowercase().collect(),
            };
            folded.push_str(&piece);
            map.extend(std::iter::repeat_n(start, piece.len()));
        }
        let mut ranges = Vec::new();
        let mut cursor = 0;
        while let Some(offset) = folded[cursor..].find(&query) {
            let begin = cursor + offset;
            let end = begin + query.len();
            let start = map[begin];
            let stop = if end < map.len() { map[end] } else { text.len() };
            if stop > start {
                ranges.push((start, stop));
            }
            cursor = end;
        }
        ranges
    }

    pub fn step_search(&mut self, delta: isize) -> bool {
        let total = self.search_hits.len() as isize;
        if total == 0 {
            return false;
        }
        let next = (self.search_current as isize + delta).rem_euclid(total) as usize;
        self.search_current = next;
        self.pending_scroll_message = self
            .search_hits
            .get(next)
            .and_then(|&i| self.messages.get(i))
            .map(|m| m.id.clone());
        true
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
                self.session_selection
                    .retain(|id| self.sessions.iter().any(|s| &s.id == id));
                if let Some(selected) = &self.selected_session
                    && !self.sessions.iter().any(|s| &s.id == selected)
                {
                    self.selected_session = None;
                    self.show_details = false;
                    self.messages.clear();
                    self.ai.close_panel();
                    self.matches = None;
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
        self.revision = self.revision.wrapping_add(1);
        self.pending_load = None;
        self.matches = None;
        self.heights.reset(0);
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

    pub fn selected_summary(&self) -> Option<&SessionSummary> {
        let id = self.selected_session.as_deref()?;
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn session_busy(&self, id: &str) -> bool {
        self.sessions
            .iter()
            .find(|s| s.id == id)
            .is_some_and(|s| s.busy)
    }

    pub fn selected_busy(&self) -> bool {
        self.selected_session
            .as_deref()
            .is_some_and(|id| self.session_busy(id))
    }

    pub fn any_selected_busy(&self) -> bool {
        self.session_selection
            .iter()
            .any(|id| self.session_busy(id))
    }

    pub fn session_links(&self) -> (Option<(String, String)>, Vec<(String, String)>) {
        let Some(active) = self.selected_session.as_deref() else {
            return (None, Vec::new());
        };
        let Some(current) = self.sessions.iter().find(|s| s.id == active) else {
            return (None, Vec::new());
        };
        let label = |title: &str| {
            let title = title.trim();
            if title.is_empty() {
                "(untitled)".to_string()
            } else {
                title.to_string()
            }
        };
        let parent = current
            .parent_id
            .as_deref()
            .and_then(|id| self.sessions.iter().find(|s| s.id == id))
            .map(|s| (s.id.clone(), label(&s.title)));
        let children = self
            .sessions
            .iter()
            .filter(|s| s.parent_id.as_deref() == Some(active))
            .map(|s| (s.id.clone(), label(&s.title)))
            .collect();
        (parent, children)
    }

    pub fn rename_selected(&mut self) -> bool {
        let Some(id) = self.selected_session.clone() else {
            return false;
        };
        if self.session_busy(&id) {
            self.set_error("This session is working. Wait for the turn to finish before renaming.");
            return false;
        }
        if self.pending_save.is_some() {
            self.set_error("Saving is in progress; please wait.");
            return false;
        }
        let title = self.title_buffer.trim().to_string();
        let now = chrono::Utc::now().timestamp_millis();
        let Some(conn) = self.conn.as_ref() else {
            self.set_error("No database connection.");
            return false;
        };
        match crate::db::rename_session(conn, &id, &title, now) {
            Ok(()) => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
                    session.title.clone_from(&title);
                    session.updated_ms = session.updated_ms.max(now);
                }
                self.session_matches = None;
                self.set_status(if title.is_empty() {
                    "Session title cleared."
                } else {
                    "Renamed session."
                });
                true
            }
            Err(error) => {
                self.set_error(format!("Could not rename session: {}", friendly_error(&error)));
                false
            }
        }
    }

    pub fn set_backup_keep(&mut self, keep: usize) {
        let keep = keep.min(100);
        if self.backup_keep == keep {
            return;
        }
        self.backup_keep = keep;
        if let Err(error) = crate::theme::save_backup_keep(keep) {
            self.set_error(format!("Could not save backup setting: {error}"));
            return;
        }
        if keep > 0 {
            match crate::db::prune_backups(&self.db_path, keep) {
                Ok(removed) if removed > 0 => {
                    self.set_status(format!("Removed {removed} old backup(s)."))
                }
                Err(error) => self.set_error(format!("Could not prune backups: {error}")),
                _ => {}
            }
        }
    }

    pub fn set_backup_enabled(&mut self, enabled: bool) {
        if self.backup_enabled == enabled {
            return;
        }
        self.backup_enabled = enabled;
        if let Err(error) = crate::theme::save_backup_enabled(enabled) {
            self.set_error(format!("Could not save backup setting: {error}"));
        } else {
            self.set_status(if enabled {
                "Automatic backups enabled."
            } else {
                "Automatic backups disabled."
            });
        }
    }

    fn prune_old_backups(&mut self) -> usize {
        if self.backup_keep == 0 {
            return 0;
        }
        crate::db::prune_backups(&self.db_path, self.backup_keep).unwrap_or(0)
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

    pub fn file_busy(&self) -> bool {
        self.file_result.is_some()
    }

    pub fn start_file(&mut self, task: FileTask, ctx: &egui::Context) -> bool {
        if self.file_busy() || self.is_saving() || self.loading() || self.ai.has_active_apply() {
            return false;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return false;
        }
        let busy = match &task {
            FileTask::Delete(ids) => ids.iter().any(|id| self.session_busy(id)),
            FileTask::Cut(..) | FileTask::DeleteMessage(_) => self.selected_busy(),
            FileTask::Import(_, true) => self.selected_busy(),
            _ => false,
        };
        if busy {
            self.set_error("This session is working. Wait for the turn to finish.");
            return false;
        }
        let tail = match &task {
            FileTask::Cut(_, index) => {
                if self.tail_size(*index) == 0 {
                    return false;
                }
                self.messages[*index..].to_vec()
            }
            _ => Vec::new(),
        };
        let Some(conn) = self.conn.take() else {
            return false;
        };
        let session = self.selected_session.clone();
        let path = self.db_path.clone();
        let version = self.loaded_version;
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        let backups = self.backup_enabled;
        self.set_status(task.label(backups));
        self.file_result = Some(rx);
        self.revision = self.revision.wrapping_add(1);
        ctx.request_repaint();
        std::thread::spawn(move || {
            let mut backup = None;
            let outcome = task.run(
                &conn,
                &path,
                session.as_deref(),
                &tail,
                version,
                &mut backup,
                backups,
            );
            let _ = tx.send(FileResult {
                conn,
                outcome,
                backup,
            });
            ctx.request_repaint();
        });
        true
    }

    pub fn poll_file(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.file_result else {
            return;
        };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.file_result = None;
                self.startup_error = Some(
                    "File operation interrupted. Reopen the editor to check the database.".into(),
                );
                return;
            }
            Ok(result) => result,
        };
        self.conn = Some(result.conn);
        self.file_result = None;
        let backup_made = result.backup.is_some();
        if result.backup.is_some() {
            self.last_backup = result.backup;
        }
        let removed = if backup_made && result.outcome.is_ok() {
            self.prune_old_backups()
        } else {
            0
        };
        match result.outcome {
            Err(error) => self.set_error(error),
            Ok(result) => {
                if let Some(n) = result.count {
                    self.tail_count = n;
                }
                let status = if removed > 0 {
                    format!("{} Removed {removed} old backup(s).", result.status)
                } else {
                    result.status
                };
                if let Some(id) = result.open {
                    self.search.clear();
                    self.open_session(&id, ctx);
                    self.set_status(status);
                    self.reload_sessions();
                } else {
                    if result.reload {
                        if let Err(error) = self.try_reload_sessions() {
                            self.set_error(error);
                            return;
                        }
                        self.close_selection();
                        self.session_selection.clear();
                    }
                    self.set_status(status);
                }
            }
        }
    }

    #[cfg(test)]
    fn wait_file(&mut self) -> bool {
        let ctx = egui::Context::default();
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.file_busy() || self.loading() {
            assert!(std::time::Instant::now() < limit, "worker timeout");
            self.poll_file(&ctx);
            self.poll_load(&ctx);
            std::thread::yield_now();
        }
        !self.status_is_error && self.conn.is_some()
    }

    #[cfg(test)]
    fn run_file(&mut self, task: FileTask) -> bool {
        self.start_file(task, &egui::Context::default()) && self.wait_file()
    }
    #[cfg(test)]
    fn cut_tail(&mut self, index: usize, path: &Path) -> bool {
        self.run_file(FileTask::Cut(path.into(), index))
    }
    #[cfg(test)]
    fn export_to(&mut self, path: &Path, count: Option<usize>) -> bool {
        self.run_file(FileTask::Json(path.into(), count))
    }
    #[cfg(test)]
    fn export_selected_to(&mut self, path: &Path) -> bool {
        self.export_to(path, None)
    }
    #[cfg(test)]
    fn import_from_path(&mut self, path: &Path) -> bool {
        self.import_file(path, false)
    }
    #[cfg(test)]
    fn import_file(&mut self, path: &Path, append: bool) -> bool {
        self.run_file(FileTask::Import(path.into(), append))
    }

    #[cfg(test)]
    pub fn save_edit(&mut self, now_ms: i64) -> bool {
        let Some(edit) = self.editing.clone() else {
            return false;
        };
        let update_result = match self.conn.as_ref() {
            Some(conn) => save_draft(
                conn,
                &self.db_path,
                &edit.target,
                &edit.original,
                &edit.buffer,
                now_ms,
            ),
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
        self.revision = self.revision.wrapping_add(1);
        self.draft_conflict = false;
        self.editing = None;
        self.apply_saved_edit_to_memory(target, new_text);
        self.set_status(format!("Saved: {label}"));
    }

    fn apply_saved_edit_to_memory(&mut self, target: &TextTarget, new_text: &str) {
        self.matches = None;
        match target {
            TextTarget::UserMessage { message_id } => {
                if let Some(msg) = self.messages.iter_mut().find(|msg| &msg.id == message_id)
                    && let Some(part) = msg.parts.iter_mut().find(|part| part.editable)
                {
                    part.text = new_text.to_string();
                }
            }
            TextTarget::AssistantPart {
                message_id,
                ordinal,
            } => {
                if let Some(msg) = self.messages.iter_mut().find(|msg| &msg.id == message_id)
                    && let Some(part) = msg
                        .parts
                        .iter_mut()
                        .find(|part| part.ordinal == *ordinal && part.editable)
                {
                    part.text = new_text.to_string();
                }
            }
            TextTarget::CompactionSummary { message_id } => {
                if let Some(msg) = self.messages.iter_mut().find(|msg| &msg.id == message_id)
                    && let Some(part) = msg.parts.iter_mut().find(|part| part.kind == "summary")
                {
                    part.text = new_text.to_string();
                }
            }
        }
    }

    pub fn start_save(&mut self, now_ms: i64, ctx: egui::Context) {
        if self.selected_busy() {
            self.set_error("This session is working. Wait for the turn to finish before saving.");
            return;
        }
        if self.draft_conflict {
            self.set_error("The original changed. Copy your draft and reopen the latest text.");
            return;
        }
        if self.pending_save.is_some() {
            self.set_error("Saving is in progress; please wait.");
            return;
        }
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let (label, target, buffer) =
            (edit.label.clone(), edit.target.clone(), edit.buffer.clone());
        let original = edit.original.clone();
        let db_path = self.db_path.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let conn = crate::db::open_db(&db_path).map_err(|e| friendly_error(&e))?;
                save_draft(&conn, &db_path, &target, &original, &buffer, now_ms)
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
            self.revision = self.revision.wrapping_add(1);
            if self.selected_session.as_deref() == Some(job.session_id.as_str()) {
                if self.loading() {
                    // An active write may have completed after the reader took its snapshot.
                    self.message_scroll_generation = self.message_scroll_generation.wrapping_add(1);
                    continue;
                }
                for edit in &job.edits {
                    self.apply_saved_edit_to_memory(&edit.target, &edit.new_text);
                }
                self.matches = None;
                if self.ai.visible
                    && let Some(id) = self.selected_session.as_deref()
                {
                    self.ai.load_targets(id, &self.messages);
                }
                self.set_status(format!("OpenCode updated {} text(s).", job.edits.len()));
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

/// Fenwick tree of measured card heights. Rows correspond to filtered groups.
#[derive(Default)]
pub(crate) struct HeightIndex {
    pub rows: Vec<f32>,
    sums: Vec<f64>,
}

impl HeightIndex {
    fn reuse_prefix(&mut self, previous: &Self, count: usize) {
        let n = count.min(previous.rows.len()).min(self.rows.len());
        if n == 0 {
            return;
        }
        self.rows[..n].copy_from_slice(&previous.rows[..n]);
        self.sums[1..=n].copy_from_slice(&previous.sums[1..=n]);
        // Only ancestors spanning the boundary also contain old measurements.
        let mut i = n + 1;
        while i < self.sums.len() {
            let first = i - i.isolate_lowest_one();
            self.sums[i] =
                previous.offset(n) as f64 - previous.offset(first) as f64 + (i - n) as f64 * 180.;
            i += i.isolate_lowest_one();
        }
    }
    fn reset(&mut self, len: usize) {
        self.rows.clear();
        self.rows.resize(len, 180.);
        self.sums.clear();
        self.sums
            .extend((0..=len).map(|i| i.isolate_lowest_one() as f64 * 180.));
    }

    pub fn update(&mut self, row: usize, height: f32) {
        let previous = std::mem::replace(&mut self.rows[row], height);
        if previous == height {
            return;
        }
        let mut i = row + 1;
        while i < self.sums.len() {
            self.sums[i] += height as f64 - previous as f64;
            i += i.isolate_lowest_one();
        }
    }

    pub fn offset(&self, mut end: usize) -> f32 {
        let mut sum = 0.;
        while end > 0 {
            sum += self.sums[end];
            end &= end - 1;
        }
        sum as f32
    }

    pub fn first_visible(&self, y: f32) -> usize {
        let mut pos = 0;
        let mut remaining = y as f64;
        let mut step = self.rows.len().next_power_of_two();
        while step > 0 {
            let next = pos + step;
            if next < self.rows.len() && self.sums[next] <= remaining {
                pos = next;
                remaining -= self.sums[next];
            }
            step >>= 1;
        }
        pos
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
    fn conflict_review_rechecks_latest_text_and_never_saves_implicitly() {
        let f = fixture();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        app.begin_edit(target.clone(), "eski".into(), "User".into());
        app.editing.as_mut().unwrap().buffer = "draft".into();
        let external = |app: &mut EditorApp, text: &str| {
            writer
                .execute(
                    "UPDATE session_message SET data=json_set(data,'$.text',?1) WHERE id='u1'",
                    [text],
                )
                .unwrap();
            app.install_snapshot(Snapshot {
                sessions: list_sessions(&writer).unwrap(),
                messages: load_messages(&writer, "s1").unwrap(),
            });
        };
        external(&mut app, "revision one");
        assert!(app.draft_conflict);
        external(&mut app, "revision two");
        assert!(!app.keep_draft(&target, "revision one"));
        assert!(app.keep_draft(&target, "revision two"));
        assert!(!app.draft_conflict && app.has_unsaved_changes());
        assert_eq!(app.editing.as_ref().unwrap().original, "revision two");
        assert_eq!(
            load_messages(&writer, "s1").unwrap()[0].parts[0].text,
            "revision two"
        );
        assert!(app.save_edit(55));
        assert_eq!(
            load_messages(&writer, "s1").unwrap()[0].parts[0].text,
            "draft"
        );
        assert_eq!(
            crate::library::versions(&app.db_path, &target).unwrap()[0].text,
            "revision two"
        );
    }

    #[test]
    fn search_ranges_are_case_insensitive_and_turkish_aware() {
        assert_eq!(
            EditorApp::search_ranges("ESP one esp ESP", "esp"),
            vec![(0, 3), (8, 11), (12, 15)]
        );
        let text = "İki ışık IŞIK";
        let ranges = EditorApp::search_ranges(text, "ışık");
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[0].0..ranges[0].1], "ışık");
        assert_eq!(&text[ranges[1].0..ranges[1].1], "IŞIK");
    }

    #[test]
    fn message_search_counts_hits_and_steps_with_wraparound() {
        let f = fixture();
        f.conn
            .execute(
                "UPDATE session_message SET data=json_set(data,'$.text','ESP one esp ESP') WHERE id='u1'",
                [],
            )
            .unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.message_search = "esp".into();
        let hits = app.filtered_messages();
        assert_eq!(hits.len(), 1);
        assert_eq!(app.search_hits.len(), 3);
        assert_eq!(app.search_current, 0);
        assert_eq!(app.pending_scroll_message.as_deref(), Some("u1"));
        assert!(app.step_search(1));
        assert_eq!(app.search_current, 1);
        assert!(app.step_search(-1));
        assert_eq!(app.search_current, 0);
        assert!(app.step_search(-1));
        assert_eq!(app.search_current, 2);
        app.message_search.clear();
        assert_eq!(app.filtered_messages().len(), 2);
        assert!(app.search_hits.is_empty());
        assert_eq!(app.search_current, 0);
    }

    #[test]
    fn message_search_highlights_hits_and_shows_the_count() {
        let f = fixture();
        f.conn
            .execute(
                "UPDATE session_message SET data=json_set(data,'$.text','ESP one esp ESP') WHERE id='u1'",
                [],
            )
            .unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.message_search = "esp".into();
        let ctx = egui::Context::default();
        crate::ui::set_theme(&ctx, true);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400., 900.),
                )),
                ..Default::default()
            },
            |ui| crate::ui::draw(&mut app, ui),
        );
        out.textures_delta.clear();
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("1 / 3 matches"))));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.sections.iter().any(|sec| sec.format.background != egui::Color32::TRANSPARENT))));
    }

    #[test]
    fn search_modal_opens_a_match_with_the_keyboard() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        let ctx = egui::Context::default();
        crate::ui::set_theme(&ctx, true);
        app.dialog = Some(crate::library::Dialog::find());
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 660.),
                    )),
                    ..Default::default()
                },
                |ui| crate::ui::draw(&mut app, ui),
            );
            out.textures_delta.clear();
            out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("Assistant") && t.galley.text().contains("yanıt")))
        };
        frame(vec![]);
        frame(vec![]);
        frame(vec![egui::Event::Text("yanıt".into())]);
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while !frame(vec![]) {
            assert!(
                std::time::Instant::now() < limit,
                "Search result never rendered"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert!(app.dialog.is_none());
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.message_search, "a1");
    }

    #[test]
    fn shortcuts_open_search_save_draft_and_guard_window_close() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let frame = |app: &mut EditorApp, key: Option<egui::Key>, close: bool| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024., 720.),
                )),
                ..Default::default()
            };
            if close {
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(egui::ViewportEvent::Close);
            }
            if let Some(key) = key {
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                });
            }
            let mut out = ctx.run_ui(input, |ui| crate::ui::draw(app, ui));
            out.textures_delta.clear();
            out.viewport_output.values().any(|o| {
                o.commands
                    .iter()
                    .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose))
            })
        };
        frame(&mut app, Some(egui::Key::K), false);
        assert!(app.dialog.is_some());
        app.dialog = None;
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "keep".into();
        assert!(frame(&mut app, None, true));
        assert!(app.confirm_close && app.has_unsaved_changes());
        app.confirm_close = false;
        frame(&mut app, Some(egui::Key::S), false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.is_saving() {
            assert!(std::time::Instant::now() < deadline);
            app.poll_save();
            std::thread::yield_now();
        }
        assert_eq!(app.messages[0].parts[0].text, "keep");
    }

    #[test]
    fn previous_versions_are_scoped_and_restore_to_a_draft() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let target = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 1,
        };
        let other = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 0,
        };
        assert!(
            crate::library::versions(&app.db_path, &target)
                .unwrap()
                .is_empty()
        );
        for (field, old, new) in [
            (&target, "yanıt", "first"),
            (&other, "düşünce", "private"),
            (&target, "first", "second"),
        ] {
            app.begin_edit(field.clone(), old.into(), "Assistant".into());
            app.editing.as_mut().unwrap().buffer = new.into();
            assert!(app.save_edit(42));
        }
        assert!(!crate::db::undo_log_path(&app.db_path).exists());
        let history = crate::library::versions(&app.db_path, &target).unwrap();
        assert_eq!(
            history.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
            ["first", "yanıt"]
        );
        app.begin_edit(target.clone(), "second".into(), "Assistant".into());
        assert!(!app.restore_draft(&other, "wrong"));
        assert!(app.restore_draft(&target, &history[0].text));
        assert!(!app.restore_draft(&target, "clobber"));
        assert!(app.has_unsaved_changes());
        assert_eq!(
            load_messages(app.conn.as_ref().unwrap(), "s1").unwrap()[1].parts[1].text,
            "second"
        );
        assert!(app.save_edit(43));
        assert_eq!(
            crate::library::versions(&app.db_path, &target).unwrap()[0].text,
            "second"
        );
    }

    #[test]
    fn library_search_finds_other_sessions_and_excludes_private_parts_by_default() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Second", "C:/demo", 20);
        f.conn
            .execute(
                "INSERT INTO session_message VALUES('other','s2','user',1,1,1,?1)",
                [
                    serde_json::json!({"text":format!("{}İstanbul 100%_✅","🙂".repeat(500))})
                        .to_string(),
                ],
            )
            .unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let find = |q, thinking| crate::library::search(&f.path, q, thinking, &stop).unwrap();
        let rows = find("istanbul 100%_", false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session, "s2");
        assert_eq!(rows[0].id, "other");
        assert!(rows[0].preview.contains("İstanbul"));
        assert!(rows[0].preview.chars().count() < 200);
        assert_eq!(find("YANIT", false)[0].id, "a1");
        assert!(find("düşünce", false).is_empty());
        assert_eq!(find("düşünce", true).len(), 1);
        assert!(find("shell", true).is_empty());
        assert!(find(" ", false).is_empty());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(find("eski", true).is_empty());
    }

    #[test]
    fn background_markdown_and_backup_are_safe() {
        let f = fixture();
        let path = f.dir.path().join("chat.md");
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let ctx = egui::Context::default();
        assert!(app.start_file(FileTask::Markdown(path.clone()), &ctx));
        assert!(!app.start_file(FileTask::Backup, &ctx));
        assert!(app.wait_file());
        let raw = std::fs::read_to_string(path).unwrap();
        assert!(raw.contains("Deneme") && raw.contains("eski") && raw.contains("yanıt"));
        assert!(!raw.contains("düşünce") && !raw.contains("shell") && !raw.contains("C:/x"));
        assert!(app.start_file(FileTask::Backup, &ctx));
        assert!(app.wait_file());
        let copy = Connection::open(app.last_backup.as_ref().unwrap()).unwrap();
        assert_eq!(load_messages(&copy, "s1").unwrap(), app.messages);
        assert!(app.conn.as_ref().unwrap().is_autocommit());
    }

    #[test]
    fn ctrl_selection_bulk_delete_backs_up_once_and_clears_selection() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Other", "C:/x", 20);
        add_session(&f.conn, "s3", "p1", "Keep", "C:/x", 30);
        let mut app = EditorApp::new(f.conn, f.path.clone());
        let ctx = egui::Context::default();
        app.select_session("s1");
        app.toggle_session_selection("s2", &ctx);
        app.toggle_session_selection("s3", &ctx);
        assert_eq!(app.session_selection, ["s1", "s2", "s3"]);
        app.toggle_session_selection("s1", &ctx);
        assert_eq!(app.session_selection, ["s2", "s3"]);
        assert_eq!(app.selected_session.as_deref(), Some("s3"));
        app.select_session("s1");
        assert_eq!(app.session_selection, ["s1"]);
        app.toggle_session_selection("s2", &ctx);
        assert_eq!(app.session_selection, ["s1", "s2"]);
        assert_eq!(app.selected_session.as_deref(), Some("s2"));
        while app.loading() {
            app.poll_load(&ctx);
            std::thread::yield_now();
        }

        assert!(
            app.run_file(FileTask::Delete(app.session_selection.clone())),
            "{}",
            app.status
        );
        assert!(!app.status_is_error, "{}", app.status);
        assert!(app.status.contains("Deleted 2 sessions"), "status: {}", app.status);
        assert!(app.selected_session.is_none());
        assert!(app.session_selection.is_empty());
        assert!(app.messages.is_empty());
        assert_eq!(
            app.sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["s3"]
        );
        let backup = Connection::open(app.last_backup.as_ref().unwrap()).unwrap();
        assert_eq!(load_messages(&backup, "s1").unwrap().len(), 2);
        let conn = Connection::open(&f.path).unwrap();
        for id in ["s1", "s2"] {
            assert!(load_messages(&conn, id).unwrap().is_empty());
            for table in ["session_v2", "session_message", "session_part"] {
                let column = if table == "session_v2" { "id" } else { "session_id" };
                let count: i64 = conn
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE {column}=?1"),
                        [id],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(count, 0, "{table} {id}");
            }
        }
        let backups = crate::db::list_backups(&f.path).unwrap();
        assert_eq!(backups.len(), 1);
        app.select_session("s3");
        app.toggle_session_selection("s3", &ctx);
        assert!(app.session_selection.is_empty());
        assert!(app.selected_session.is_none());
    }

    #[test]
    fn delete_message_backs_up_and_removes_only_the_target() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");
        assert!(app.run_file(FileTask::DeleteMessage("a1".into())), "{}", app.status);
        assert!(!app.status_is_error, "{}", app.status);
        assert!(app.status.contains("Deleted message"), "{}", app.status);
        assert_eq!(app.messages.len(), 1);
        assert_eq!(app.messages[0].id, "u1");
        let backup = Connection::open(app.last_backup.as_ref().unwrap()).unwrap();
        assert_eq!(load_messages(&backup, "s1").unwrap().len(), 2);
        let conn = Connection::open(&f.path).unwrap();
        assert_eq!(load_messages(&conn, "s1").unwrap().len(), 1);
        let parts: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM session_part WHERE message_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(parts, 0);
        assert!(!app.run_file(FileTask::DeleteMessage("missing".into())));
        assert!(app.status_is_error);
    }

    #[test]
    fn automatic_backups_are_optional_but_manual_backup_still_works() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.backup_enabled = false;
        app.select_session("s1");
        assert!(app.run_file(FileTask::DeleteMessage("a1".into())), "{}", app.status);
        assert!(!app.status_is_error);
        assert!(app.last_backup.is_none());
        assert!(crate::db::list_backups(&f.path).unwrap().is_empty());
        assert!(app.conn.as_ref().unwrap().is_autocommit());
        assert!(app.run_file(FileTask::Delete(vec!["s1".into()])), "{}", app.status);
        assert!(!app.status_is_error);
        assert!(app.last_backup.is_none());
        assert!(crate::db::list_backups(&f.path).unwrap().is_empty());
        let ctx = egui::Context::default();
        assert!(app.start_file(FileTask::Backup, &ctx));
        assert!(app.wait_file());
        assert!(app.last_backup.is_some());
        assert_eq!(crate::db::list_backups(&f.path).unwrap().len(), 1);
        app.backup_enabled = true;
    }

    #[test]
    fn disabled_backups_skip_import_and_cut_snapshots() {
        let f = fixture();
        let export = f.dir.path().join("export.json");
        let cut = f.dir.path().join("cut.json");
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.backup_enabled = false;
        app.select_session("s1");
        assert!(app.export_selected_to(&export));
        assert!(app.cut_tail(0, &cut), "{}", app.status);
        assert!(!app.status_is_error, "{}", app.status);
        assert!(app.status.contains("Exported and deleted"), "{}", app.status);
        assert!(app.last_backup.is_none());
        assert!(crate::db::list_backups(&f.path).unwrap().is_empty());
        assert!(app.import_from_path(&export), "{}", app.status);
        assert!(!app.status_is_error, "{}", app.status);
        assert!(app.status.contains("Imported"), "{}", app.status);
        assert!(app.last_backup.is_none());
        assert!(crate::db::list_backups(&f.path).unwrap().is_empty());
        assert_eq!(app.sessions.len(), 2);
    }

    #[test]
    fn busy_session_blocks_save_delete_cut_rename_and_message_delete() {
        let f = fixture();
        f.conn
            .execute(
                "UPDATE session_v2 SET time_busy=200, time_idle=100 WHERE id='s1'",
                [],
            )
            .unwrap();
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.select_session("s1");
        assert!(app.selected_busy());
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni".into();
        let ctx = egui::Context::default();
        app.start_save(123, ctx.clone());
        assert!(app.pending_save.is_none());
        assert!(app.status.contains("working"));
        assert!(!app.start_file(FileTask::Delete(vec!["s1".into()]), &ctx));
        assert!(!app.start_file(FileTask::DeleteMessage("u1".into()), &ctx));
        assert!(!app.start_file(FileTask::Cut(f.path.with_extension("json"), 0), &ctx));
        app.title_buffer = "Renamed".into();
        assert!(!app.rename_selected());
        assert_eq!(
            app.sessions.iter().find(|s| s.id == "s1").unwrap().title,
            "Deneme"
        );

        app.conn
            .as_ref()
            .unwrap()
            .execute("UPDATE session_v2 SET time_idle=300 WHERE id='s1'", [])
            .unwrap();
        app.reload_sessions();
        assert!(!app.selected_busy());
        assert!(app.rename_selected(), "{}", app.status);
        assert_eq!(
            app.sessions.iter().find(|s| s.id == "s1").unwrap().title,
            "Renamed"
        );
        let conn = Connection::open(&f.path).unwrap();
        let title: String = conn
            .query_row("SELECT title FROM session_v2 WHERE id='s1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(title, "Renamed");
    }

    #[test]
    fn backup_retention_prunes_old_backups_after_new_backup() {
        let f = fixture();
        let base = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        for i in 0..3 {
            let path = f
                .path
                .with_file_name(format!("opencode.db.bak-2026010{}-100000", i + 1));
            std::fs::write(&path, "x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(base + std::time::Duration::from_secs(i * 10))
                .unwrap();
        }
        let mut app = EditorApp::new(f.conn, f.path.clone());
        app.backup_keep = 2;
        let ctx = egui::Context::default();
        assert!(app.start_file(FileTask::Backup, &ctx));
        assert!(app.wait_file());
        assert!(app.status.contains("Removed 2 old backup"), "{}", app.status);
        let backups = crate::db::list_backups(&f.path).unwrap();
        assert_eq!(backups.len(), 2);
        let new_name = app
            .last_backup
            .as_ref()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy();
        assert!(backups.iter().any(|b| b.name == new_name));
        assert!(!f.path.with_file_name("opencode.db.bak-20260101-100000").exists());
    }

    #[test]
    fn session_links_find_parent_and_children() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Child A", "C:/x", 20);
        add_session(&f.conn, "s3", "p1", "Child B", "C:/x", 30);
        f.conn
            .execute_batch("UPDATE session_v2 SET parent_id='s1' WHERE id IN ('s2','s3')")
            .unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let (parent, children) = app.session_links();
        assert!(parent.is_none());
        let mut ids: Vec<_> = children.iter().map(|(id, _)| id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["s2", "s3"]);
        app.select_session("s2");
        let (parent, children) = app.session_links();
        assert_eq!(parent.as_ref().map(|(id, _)| id.as_str()), Some("s1"));
        assert_eq!(parent.as_ref().map(|(_, title)| title.as_str()), Some("Deneme"));
        assert!(children.is_empty());
    }

    #[test]
    fn details_modal_renders_in_app() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.title_buffer = "Deneme".into();
        app.show_details = true;
        let ctx = egui::Context::default();
        crate::ui::set_theme(&ctx, true);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                ..Default::default()
            },
            |ui| crate::ui::draw(&mut app, ui),
        );
        out.textures_delta.clear();
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Session details")));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Directory")));
    }

    #[test]
    fn ctrl_click_adds_a_second_session_in_the_ui() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Other", "C:/x", 20);
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let ctx = egui::Context::default();
        crate::ui::set_theme(&ctx, true);
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| crate::ui::draw(&mut app, ui));
            out.textures_delta.clear();
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "Other" => {
                    Some(t.pos + egui::vec2(3., 3.))
                }
                _ => None,
            })
        };
        let pos = frame(vec![]).expect("session title");
        frame(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
            egui::Event::PointerMoved(pos),
        ]);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!(app.session_selection, ["s1", "s2"]);
        assert_eq!(app.selected_session.as_deref(), Some("s2"));
    }

    #[test]
    fn delete_confirmation_is_an_in_app_modal() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.confirm = Some(Confirm::DeleteSessions(vec!["s1".into()]));
        let ctx = egui::Context::default();
        crate::ui::set_theme(&ctx, true);
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| crate::ui::draw(&mut app, ui));
            out.textures_delta.clear();
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "Cancel" => {
                    Some(t.pos + egui::vec2(3., 3.))
                }
                _ => None,
            })
        };
        let pos = frame(vec![]).expect("modal cancel button");
        frame(vec![egui::Event::PointerMoved(pos)]);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        assert!(app.confirm.is_none());
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
    }

    #[test]
    fn export_refuses_to_clobber_existing_files() {
        let f = fixture();
        let path = f.dir.path().join("keep.json");
        std::fs::write(&path, "keep").unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        assert!(!app.export_selected_to(&path));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "keep");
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
        assert!(app.last_backup.is_some());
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
        let model = crate::ai::ModelChoice {
            provider_id: "p".into(),
            model_id: "m".into(),
            name: "Deneme Modeli".into(),
            variants: vec!["low".into(), "high".into(), "max".into()],
            default_variant: Some("high".into()),
            ..Default::default()
        };
        app.ai.models = vec![model.clone()];
        app.ai.select_model(model);
        app.ai.selected_variant = Some("max".into());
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
        assert!(labels.contains(&"Variant"));
        assert!(labels.contains(&"Max"));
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
    fn height_index_tracks_dynamic_groups() {
        let mut index = HeightIndex::default();
        index.reset(100_000);
        assert_eq!(index.first_visible(0.), 0);
        assert_eq!(index.first_visible(179.), 0);
        assert_eq!(index.first_visible(180.), 1);
        index.update(0, 300.);
        index.update(1, 100.);
        assert_eq!(index.first_visible(399.), 1);
        assert_eq!(index.first_visible(400.), 2);
        assert_eq!(index.offset(100_000), 18_000_040.);
        assert_eq!(index.first_visible(20_000_000.), 99_999);
        index.reset(2);
        assert_eq!(index.offset(2), 360.);
    }

    #[test]
    fn dark_mode_button_switches_both_ways_without_losing_draft() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path);
        app.theme_path = Some(f.dir.path().join("theme"));
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "draft".into();
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let mut render = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    ..Default::default()
                },
                |ui| crate::ui::draw(&mut app, ui),
            );
            out.textures_delta.clear();
            out.shapes
        };
        for (label, dark) in [("Dark mode", true), ("Light mode", false)] {
            let shapes = render(vec![]);
            let pos = shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + egui::vec2(5., 5.))
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                render(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                ]);
            }
            render(vec![]);
            assert_eq!(ctx.style_of(ctx.theme()).visuals.dark_mode, dark);
            assert_eq!(crate::theme::load_dark(&f.dir.path().join("theme")), dark);
        }
        assert_eq!(app.editing.unwrap().buffer, "draft");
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
    fn save_edit_success_updates_messages_with_private_history() {
        let f = fixture();
        let path = f.path.clone();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        app.begin_edit(target.clone(), "eski".into(), "User".into());
        app.editing.as_mut().unwrap().buffer = "yeni metin".into();

        let saved = app.save_edit(12345);

        assert!(saved);
        assert!(app.editing.is_none());
        assert!(!app.status_is_error, "status: {}", app.status);
        assert!(app.status.contains("Saved"), "status: {}", app.status);
        assert_eq!(app.messages[0].parts[0].text, "yeni metin");
        let undo_path = f.dir.path().join("opencode.db.undo.jsonl");
        assert!(!undo_path.exists());
        assert_eq!(crate::db::version_history(&path, &target)[0].1, "eski");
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
    fn async_save_updates_messages_with_private_history() {
        let f = fixture();
        let path = f.path.clone();
        let mut app = EditorApp::new(f.conn, path.clone());
        app.select_session("s1");
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        app.begin_edit(target.clone(), "eski".into(), "User".into());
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
        assert!(!undo_path.exists());
        assert_eq!(crate::db::version_history(&path, &target)[0].1, "eski");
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
        assert!(app.last_backup.is_some());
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
    fn live_sync_reuses_measured_prefix_across_group_boundaries() {
        let mut old = HeightIndex::default();
        old.reset(31);
        for i in 0..31 {
            old.update(i, 80. + i as f32);
        }
        for n in 0..=31 {
            let mut new = HeightIndex::default();
            new.reset(42);
            new.reuse_prefix(&old, n);
            let mut sum = 0.;
            for i in 0..42 {
                assert_eq!(new.offset(i), sum);
                assert_eq!(new.first_visible(sum), i);
                sum += if i < n { 80. + i as f32 } else { 180. };
            }
            assert_eq!(new.offset(42), sum);
        }
    }

    #[test]
    fn live_sync_renders_new_message_without_refresh_or_input() {
        let f = fixture();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let (tx, rx) = mpsc::channel();
        ctx.set_request_repaint_callback(move |_| {
            let _ = tx.send(());
        });
        app.start_sync(&ctx);
        let mut inserted = false;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200., 850.),
                    )),
                    ..Default::default()
                },
                |ui| crate::ui::draw(&mut app, ui),
            );
            out.textures_delta.clear();
            let shows = |label: &str| {
                out.shapes
                    .iter()
                    .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))
            };
            if shows("External writer message") {
                assert!(shows("Live"));
                break;
            }
            if !inserted && shows("Live") {
                writer.execute("INSERT INTO session_message VALUES('u3','s1','user',3,0,0,'{\"text\":\"External writer message\"}')",[]).unwrap();
                inserted = true;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!remaining.is_zero(), "no automatic UI update");
            rx.recv_timeout(remaining)
                .expect("worker must request a repaint");
        }
    }

    #[test]
    fn live_sync_preserves_hidden_tool_output_delete_guard() {
        let f = fixture();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        writer.execute_batch("UPDATE session_part SET data=json_set(data,'$.state.output','changed') WHERE ordinal=2").unwrap();
        app.start_sync(&egui::Context::default());
        wait_sync(&mut app, |a| a.sync_ready);
        assert!(!app.cut_tail(1, &f.dir.path().join("cut.json")));
    }

    #[test]
    fn live_sync_keeps_ai_selection_and_scroll_heights() {
        let f = fixture();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.filtered_indices();
        app.heights.update(0, 321.);
        app.open_ai_for(&TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 1,
        });
        app.ai.instruction = "Shorten".into();
        app.start_sync(&egui::Context::default());
        for i in 1..=12 {
            writer.execute("UPDATE session_part SET data=json_set(data,'$.text',?1) WHERE message_id='a1' AND ordinal=1",[format!("token {i}")]).unwrap();
        }
        wait_sync(&mut app, |a| a.messages[1].parts[1].text == "token 12");
        assert_eq!(app.heights.rows[0], 321.);
        assert_eq!(app.ai.selected_count(), 1);
        assert_eq!(app.ai.selected_char_count(), 8);
        assert_eq!(app.ai.instruction, "Shorten");
    }

    #[test]
    fn live_sync_tracks_wal_commits_without_resetting_the_view() {
        let f = fixture();
        f.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.pending_scroll_to_bottom = false;
        let generation = app.message_scroll_generation;
        app.search = "renamed".into();
        app.message_search = "remote".into();
        assert!(app.session_indices().is_empty());
        assert!(app.filtered_indices().is_empty());
        app.start_sync(&egui::Context::default());
        writer.execute_batch("BEGIN; UPDATE session_v2 SET title='renamed' WHERE id='s1';
        UPDATE session_part SET data=json_set(data,'$.text','remote') WHERE message_id='a1' AND ordinal=1;
        INSERT INTO session_message VALUES('u2','s1','user',3,0,0,'{\"text\":\"remote\"}');").unwrap();
        wait_sync(&mut app, |a| a.sync_ready);
        assert_eq!(app.messages.len(), 2);
        assert_eq!(app.sessions[0].title, "Deneme");
        writer.execute_batch("COMMIT").unwrap();
        add_session(&writer, "s2", "p1", "New", "C:/y", 99);
        wait_sync(&mut app, |a| a.sessions.len() == 2 && a.messages.len() == 3);
        assert_eq!(app.sessions[0].id, "s2");
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.session_indices().as_ref(), &[1]);
        assert_eq!(app.filtered_indices().as_ref(), &[1, 2]);
        assert_eq!(app.message_scroll_generation, generation);
        assert!(!app.pending_scroll_to_bottom);
        writer.execute_batch("BEGIN; DELETE FROM session_v2; ROLLBACK; DELETE FROM session_message WHERE id='u2'").unwrap();
        wait_sync(&mut app, |a| a.messages.len() == 2);
        assert_eq!(app.sessions.len(), 2);
        writer
            .execute_batch("DELETE FROM session_v2 WHERE id='s1'")
            .unwrap();
        wait_sync(&mut app, |a| a.selected_session.is_none());
        assert!(app.messages.is_empty());
    }

    fn wait_sync(app: &mut EditorApp, done: impl Fn(&EditorApp) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            app.poll_sync();
            if done(app) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "sync timeout: {:?}",
                app.sync_error
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn live_sync_protects_drafts_and_recovers_after_lock() {
        let f = fixture();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "draft".into();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        app.start_sync(&egui::Context::default());
        wait_sync(&mut app, |a| a.sync_error.is_some());
        writer.execute_batch("UPDATE session_message SET data=json_set(data,'$.text','new') WHERE id='u1'; COMMIT").unwrap();
        wait_sync(&mut app, |a| {
            a.sync_ready && a.messages[0].parts[0].text == "new"
        });
        assert!(app.sync_error.is_none());
        assert!(app.draft_conflict);
        assert_eq!(app.editing.as_ref().unwrap().buffer, "draft");
        writer
            .execute_batch("DELETE FROM session_v2 WHERE id='s1'")
            .unwrap();
        wait_sync(&mut app, |a| a.sessions.is_empty());
        assert!(app.draft_conflict && app.has_unsaved_changes());
        app.cancel_edit();
        assert!(!app.draft_conflict);
        assert!(app.selected_session.is_none());
    }

    #[test]
    fn live_sync_rejects_superseded_snapshots() {
        let f = fixture();
        add_session(&f.conn, "s2", "p1", "Other", "C:/y", 99);
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.start_sync(&egui::Context::default());
        wait_sync(&mut app, |a| a.sync_inflight.is_some());
        app.select_session("s2");
        wait_sync(&mut app, |a| a.sync_ready);
        assert_eq!(app.selected_session.as_deref(), Some("s2"));
        assert!(app.messages.is_empty());
    }

    #[test]
    fn manual_save_rejects_a_concurrent_change_even_before_sync() {
        let f = fixture();
        let writer = Connection::open(&f.path).unwrap();
        let mut app = EditorApp::new(f.conn, f.path);
        app.select_session("s1");
        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "User".into(),
        );
        app.editing.as_mut().unwrap().buffer = "my draft".into();
        writer
            .execute(
                "UPDATE session_message SET data=json_set(data,'$.text','remote') WHERE id='u1'",
                [],
            )
            .unwrap();
        assert!(!app.save_edit(10));
        assert_eq!(app.editing.as_ref().unwrap().buffer, "my draft");
        assert_eq!(
            load_messages(&writer, "s1").unwrap()[0].parts[0].text,
            "remote"
        );
        assert!(!crate::db::undo_log_path(&app.db_path).exists());
    }

    #[test]
    fn recovery_opens_valid_local_database_and_refuses_wrong_schema() {
        let f = fixture();
        let mut app = EditorApp::with_error(f.path.with_extension("missing"), "missing".into());
        let ctx = egui::Context::default();
        let wrong = f.path.with_extension("wrong");
        Connection::open(&wrong).unwrap();
        assert!(!app.recover_database(wrong, &ctx));
        assert!(app.conn.is_none());
        assert!(app.recover_database(f.path, &ctx));
        assert_eq!(app.sessions.len(), 1);
        assert!(app.startup_error.is_none());
        assert!(app.live.is_some());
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
