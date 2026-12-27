use crate::db::{
    backup_database, fold_turkish, friendly_error, list_sessions, load_messages,
    unique_backup_path, update_text_with_undo,
};
use crate::model::{MessageItem, PartItem, SessionSummary, TextTarget};
use crate::transfer::{export_session_json, import_session_json};
use eframe::egui;
use rusqlite::Connection;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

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

pub struct EditorApp {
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
    pub(crate) message_scroll_generation: u64,
    pub(crate) pending_scroll_to_bottom: bool,
    pending_save: Option<Receiver<SaveOutcome>>,
}

impl EditorApp {
    pub fn new(conn: Connection, db_path: PathBuf) -> Self {
        let mut app = Self {
            conn: Some(conn),
            db_path,
            sessions: Vec::new(),
            search: String::new(),
            selected_session: None,
            messages: Vec::new(),
            editing: None,
            message_search: String::new(),
            status: "Hazır. Soldan bir oturum seçin.".to_string(),
            status_is_error: false,
            backup_done: false,
            startup_error: None,
            show_about: false,
            message_scroll_generation: 0,
            pending_scroll_to_bottom: false,
            pending_save: None,
        };
        app.reload_sessions();
        app
    }

    pub fn with_error(db_path: PathBuf, message: String) -> Self {
        Self {
            conn: None,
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
            message_scroll_generation: 0,
            pending_scroll_to_bottom: false,
            pending_save: None,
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
        self.set_error("Kaydedilmemiş değişiklik var; önce Kaydet veya İptal.");
    }

    fn save_pending(&mut self) -> bool {
        if self.pending_save.is_some() {
            self.set_error("Kaydetme sürüyor; lütfen bekleyin.");
            true
        } else {
            false
        }
    }

    pub fn begin_edit(&mut self, target: TextTarget, original: String, label: String) {
        if self.save_pending() {
            return;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return;
        }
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
        self.set_status("Düzenleme iptal edildi.");
    }

    pub fn select_session(&mut self, id: &str) {
        if self.save_pending() {
            return;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return;
        }
        self.selected_session = Some(id.to_string());
        self.editing = None;
        self.message_search.clear();
        self.message_scroll_generation = self.message_scroll_generation.wrapping_add(1);
        self.pending_scroll_to_bottom = true;
        self.reload_messages();
    }

    pub(crate) fn filtered_messages(&self) -> Vec<&MessageItem> {
        let trimmed = self.message_search.trim();
        if trimmed.is_empty() {
            return self.messages.iter().collect();
        }
        let q_turkish = fold_turkish(trimmed);
        let q_plain = trimmed.to_lowercase();
        self.messages
            .iter()
            .filter(|msg| {
                let haystacks = std::iter::once(msg.id.as_str())
                    .chain(std::iter::once(role_label(&msg.role)))
                    .chain(msg.parts.iter().map(|part| part.text.as_str()));
                haystacks.into_iter().any(|text| {
                    fold_turkish(text).contains(&q_turkish)
                        || text.to_lowercase().contains(&q_plain)
                })
            })
            .collect()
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
                if let Some(selected) = &self.selected_session {
                    if !self.sessions.iter().any(|s| &s.id == selected) {
                        self.selected_session = None;
                        self.messages.clear();
                    }
                }
                Ok(())
            }
            Err(e) => Err(format!("Oturumlar yüklenemedi: {}", friendly_error(&e))),
        }
    }

    pub fn reload_sessions(&mut self) {
        if let Err(message) = self.try_reload_sessions() {
            self.set_error(message);
        }
    }

    fn try_reload_messages(&mut self) -> Result<(), String> {
        let Some(id) = self.selected_session.clone() else {
            self.messages.clear();
            return Ok(());
        };
        let result = match self.conn.as_ref() {
            Some(conn) => load_messages(conn, &id),
            None => return Ok(()),
        };
        match result {
            Ok(messages) => {
                self.messages = messages;
                Ok(())
            }
            Err(e) => Err(format!("Mesajlar yüklenemedi: {}", friendly_error(&e))),
        }
    }

    pub fn reload_messages(&mut self) {
        if let Err(message) = self.try_reload_messages() {
            self.set_error(message);
        }
    }

    fn ensure_backup(&mut self) -> bool {
        if self.backup_done {
            return true;
        }
        let backup_result = {
            let Some(conn) = self.conn.as_ref() else {
                self.set_error("Veritabanı bağlantısı yok.");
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
                    "Yedek alınamadı, kayıt yapılmadı: {}",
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
            .unwrap_or("opencode-oturumu");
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
            "opencode-oturumu".to_string()
        } else {
            safe.chars().take(60).collect()
        };
        format!(
            "{safe}-{}.json",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        )
    }

    pub fn export_selected_to(&mut self, path: &Path) -> bool {
        if self.save_pending() {
            return false;
        }
        if self.has_unsaved_changes() {
            self.warn_unsaved();
            return false;
        }
        let Some(session_id) = self.selected_session.clone() else {
            self.set_error("Önce bir oturum seçin.");
            return false;
        };
        let result = match self.conn.as_ref() {
            Some(conn) => export_session_json(conn, &session_id),
            None => {
                self.set_error("Veritabanı bağlantısı yok.");
                return false;
            }
        };
        let exported = match result {
            Ok(value) => value,
            Err(message) => {
                self.set_error(format!("Dışa aktarılamadı: {message}"));
                return false;
            }
        };
        let json = match serde_json::to_string_pretty(&exported) {
            Ok(json) => json,
            Err(e) => {
                self.set_error(format!("Dışa aktarılamadı: {e}"));
                return false;
            }
        };
        if let Err(e) = std::fs::write(path, json) {
            self.set_error(format!("Dosya yazılamadı: {e}"));
            return false;
        }
        self.set_status(format!("Dışa aktarıldı: {}", path.display()));
        true
    }

    pub fn import_from_path(&mut self, path: &Path) -> bool {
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
                self.set_error(format!("Dosya okunamadı: {e}"));
                return false;
            }
        };
        let payload: Value = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(e) => {
                self.set_error(format!("Geçersiz JSON dosyası: {e}"));
                return false;
            }
        };
        if !self.ensure_backup() {
            return false;
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let result = match self.conn.as_ref() {
            Some(conn) => import_session_json(conn, &payload, now_ms),
            None => {
                self.set_error("Veritabanı bağlantısı yok.");
                return false;
            }
        };
        match result {
            Ok(imported) => {
                self.editing = None;
                self.reload_sessions();
                self.select_session(&imported.session_id);
                self.set_status(format!(
                    "İçe aktarıldı: {} ({} mesaj, yeni oturum {})",
                    imported.title, imported.message_count, imported.session_id
                ));
                true
            }
            Err(message) => {
                self.set_error(format!("İçe aktarılamadı: {message}"));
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
                self.set_error("Veritabanı bağlantısı yok.");
                return false;
            }
        };
        match update_result {
            Ok(_) => {
                self.finish_saved(&edit.label, &edit.target, &edit.buffer);
                true
            }
            Err(e) => {
                self.set_error(format!("Kaydedilemedi: {}", friendly_error(&e)));
                false
            }
        }
    }

    fn finish_saved(&mut self, label: &str, target: &TextTarget, new_text: &str) {
        self.editing = None;
        self.apply_saved_edit_to_memory(target, new_text);
        self.set_status(format!("Kaydedildi: {label}"));
    }

    fn apply_saved_edit_to_memory(&mut self, target: &TextTarget, new_text: &str) {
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

    pub fn start_save(&mut self, now_ms: i64) {
        if self.pending_save.is_some() {
            self.set_error("Kaydetme sürüyor; lütfen bekleyin.");
            return;
        }
        let Some(edit) = self.editing.clone() else {
            return;
        };
        let db_path = self.db_path.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let conn = crate::db::open_db(&db_path).map_err(|e| friendly_error(&e))?;
                update_text_with_undo(&conn, &db_path, &edit.target, &edit.buffer, now_ms)
                    .map_err(|e| format!("Kaydedilemedi: {}", friendly_error(&e)))?;
                Ok(())
            })();
            let _ = sender.send(SaveOutcome {
                label: edit.label.clone(),
                target: edit.target.clone(),
                new_text: edit.buffer.clone(),
                result,
            });
        });
        self.pending_save = Some(receiver);
        self.set_status("Kaydediliyor...");
    }

    pub fn poll_save(&mut self, ctx: &egui::Context) {
        let outcome = match self.pending_save.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(16));
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending_save = None;
                    self.set_error("Kaydetme işlemi beklenmedik şekilde sonlandı.");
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
        "user" => "Kullanıcı",
        "assistant" => "Asistan",
        "system" => "Sistem",
        "synthetic" => "Sentetik",
        "compaction" => "Sıkıştırma özeti",
        "idle" => "Durum",
        other => other,
    }
}

pub(crate) fn kind_label(kind: &str) -> &str {
    match kind {
        "text" => "Metin",
        "reasoning" => "Akıl yürütme",
        "tool" => "Araç",
        "summary" => "Özet",
        "idle" => "Durum",
        other => other,
    }
}

pub(crate) fn target_desc(target: &TextTarget) -> String {
    match target {
        TextTarget::UserMessage { .. } => "Kullanıcı mesajı".to_string(),
        TextTarget::AssistantPart { ordinal, .. } => {
            format!("Asistan metni (parça {ordinal})")
        }
        TextTarget::CompactionSummary { .. } => "Sıkıştırma özeti".to_string(),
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
    fn begin_edit_and_cancel_manage_buffer() {
        let f = fixture();
        let mut app = EditorApp::new(f.conn, f.path.clone());

        app.begin_edit(
            TextTarget::UserMessage {
                message_id: "u1".into(),
            },
            "eski".into(),
            "Kullanıcı".into(),
        );

        let edit = app.editing.as_ref().unwrap();
        assert_eq!(edit.buffer, "eski");
        assert_eq!(edit.original, "eski");
        assert_eq!(edit.label, "Kullanıcı");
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
            "Kullanıcı".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni metin".into();

        let saved = app.save_edit(12345);

        assert!(saved);
        assert!(app.editing.is_none());
        assert!(!app.status_is_error, "status: {}", app.status);
        assert!(app.status.contains("Kaydedildi"), "status: {}", app.status);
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
            "Asistan".into(),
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
            "Sıkıştırma özeti".into(),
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
            "Asistan".into(),
        );
        app.editing.as_mut().unwrap().buffer = "değiştirilmiş araç çıktısı".into();

        let saved = app.save_edit(1);

        assert!(!saved);
        assert!(app.status_is_error);
        assert!(
            app.status.contains("düzenlenemez"),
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
        app.begin_edit(user_target.clone(), "eski".into(), "Kullanıcı".into());
        app.editing.as_mut().unwrap().buffer = "değişti".into();
        assert!(app.has_unsaved_changes());

        app.select_session("s2");
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.editing.as_ref().unwrap().buffer, "değişti");
        assert!(
            app.status.contains("Kaydedilmemiş"),
            "status: {}",
            app.status
        );

        app.begin_edit(
            TextTarget::AssistantPart {
                message_id: "a1".into(),
                ordinal: 0,
            },
            "düşünce".into(),
            "Asistan".into(),
        );
        assert_eq!(app.editing.as_ref().unwrap().target, user_target);
        assert_eq!(app.editing.as_ref().unwrap().buffer, "değişti");

        app.refresh();
        assert_eq!(app.selected_session.as_deref(), Some("s1"));
        assert_eq!(app.editing.as_ref().unwrap().buffer, "değişti");
        assert!(
            app.status.contains("Kaydedilmemiş"),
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
            "Kullanıcı".into(),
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
            "Kullanıcı".into(),
        );
        app.editing.as_mut().unwrap().buffer = "asenkron yeni".into();

        app.start_save(54321);

        let ctx = egui::Context::default();
        let started = std::time::Instant::now();
        while app.pending_save.is_some() && started.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.poll_save(&ctx);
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
            "Kullanıcı".into(),
        );
        app.editing.as_mut().unwrap().buffer = "yeni".into();

        let saved = app.save_edit(1);

        assert!(!saved);
        assert!(app.status_is_error);
        assert!(app.status.contains("meşgul"), "status: {}", app.status);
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
        assert!(
            app.status.contains("Dışa aktarıldı"),
            "status: {}",
            app.status
        );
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
        assert!(
            app.status.contains("İçe aktarıldı"),
            "status: {}",
            app.status
        );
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
            "Kullanıcı".into(),
        );
        app.editing.as_mut().unwrap().buffer = "değişti".into();

        assert!(!app.export_selected_to(&path));
        assert!(!path.exists());
        assert!(
            app.status.contains("Kaydedilmemiş"),
            "status: {}",
            app.status
        );
        assert!(!app.import_from_path(&path));
        assert!(
            app.status.contains("Kaydedilmemiş"),
            "status: {}",
            app.status
        );

        app.cancel_edit();
        let missing = f.dir.path().join("yok.json");
        assert!(!app.import_from_path(&missing));
        assert!(
            app.status.contains("Dosya okunamadı"),
            "status: {}",
            app.status
        );
        let bad = f.dir.path().join("bozuk.json");
        std::fs::write(&bad, "{bozuk").unwrap();
        assert!(!app.import_from_path(&bad));
        assert!(
            app.status.contains("Geçersiz JSON"),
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
