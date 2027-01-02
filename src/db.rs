use crate::model::{MessageItem, PartItem, SessionSummary, TextTarget};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const BUSY_TIMEOUT_MS: u64 = 5000;
const HISTORY_LIMIT: usize = 16 * 1024 * 1024;

struct UndoEntry {
    key: PathBuf,
    time_ms: i64,
    table: &'static str,
    id: String,
    ordinal: Option<i64>,
    kind: String,
    field: &'static str,
    old_value: String,
}

fn history_queue() -> &'static Mutex<(VecDeque<UndoEntry>, usize)> {
    static HISTORY: OnceLock<Mutex<(VecDeque<UndoEntry>, usize)>> = OnceLock::new();
    HISTORY.get_or_init(|| Mutex::new((VecDeque::new(), 0)))
}

fn history_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn version_history(db_path: &Path, target: &TextTarget) -> Vec<(i64, String)> {
    let key = history_key(db_path);
    let queue = history_queue();
    let guard = queue.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .0
        .iter()
        .rev()
        .filter(|e| e.key == key && e.matches(target))
        .take(50)
        .map(|e| (e.time_ms, e.old_value.clone()))
        .collect()
}

impl UndoEntry {
    fn matches(&self, target: &TextTarget) -> bool {
        match target {
            TextTarget::UserMessage { message_id } => {
                self.table == "session_message"
                    && self.id == *message_id
                    && self.kind == "user"
                    && self.ordinal.is_none()
                    && self.field == "text"
            }
            TextTarget::CompactionSummary { message_id } => {
                self.table == "session_message"
                    && self.id == *message_id
                    && self.kind == "compaction"
                    && self.ordinal.is_none()
                    && self.field == "summary"
            }
            TextTarget::AssistantPart {
                message_id,
                ordinal,
            } => {
                self.table == "session_part"
                    && self.id == *message_id
                    && self.ordinal == Some(*ordinal)
                    && matches!(self.kind.as_str(), "text" | "reasoning")
                    && self.field == "text"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: SystemTime,
}

pub fn open_db(path: &Path) -> rusqlite::Result<Connection> {
    if !path.is_file() {
        return Err(rusqlite::Error::InvalidPath(path.to_path_buf()));
    }
    let _ = std::fs::remove_file(undo_log_path(path));
    let conn = Connection::open(path)?;
    let _ = conn.execute_batch("PRAGMA secure_delete=ON;");
    conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
    Ok(conn)
}

pub fn list_sessions(conn: &Connection) -> rusqlite::Result<Vec<SessionSummary>> {
    let mut stmt = conn.prepare(
        "SELECT id, COALESCE(title, ''), COALESCE(directory, ''), time_updated, time_created, \
         COALESCE(parent_id, ''), COALESCE(time_busy, 0), COALESCE(time_idle, 0), \
         COALESCE(agent, ''), COALESCE(model, ''), COALESCE(cost, 0), \
         COALESCE(tokens_input, 0), COALESCE(tokens_output, 0), COALESCE(tokens_reasoning, 0) \
         FROM session_v2 ORDER BY time_updated DESC, id DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        let busy_at: i64 = row.get(6)?;
        let idle_at: i64 = row.get(7)?;
        let parent_id: String = row.get(5)?;
        Ok(SessionSummary {
            id: row.get(0)?,
            title: row.get(1)?,
            directory: row.get(2)?,
            updated_ms: row.get(3)?,
            created_ms: row.get(4)?,
            parent_id: (!parent_id.is_empty()).then_some(parent_id),
            busy: busy_at > 0 && busy_at > idle_at,
            agent: row.get(8)?,
            model: row.get(9)?,
            cost: row.get(10)?,
            tokens_input: row.get(11)?,
            tokens_output: row.get(12)?,
            tokens_reasoning: row.get(13)?,
        })
    })?;
    rows.collect()
}

pub fn rename_session(
    conn: &Connection,
    id: &str,
    title: &str,
    now_ms: i64,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE session_v2 SET title=?1, time_updated=MAX(time_updated,?2) WHERE id=?3",
        params![title, now_ms, id],
    )?;
    if changed == 1 {
        Ok(())
    } else {
        Err(rusqlite::Error::QueryReturnedNoRows)
    }
}

pub fn delete_message(
    conn: &Connection,
    session_id: &str,
    message_id: &str,
    now_ms: i64,
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM session_part WHERE session_id=?1 AND message_id=?2",
        params![session_id, message_id],
    )?;
    let changed = tx.execute(
        "DELETE FROM session_message WHERE session_id=?1 AND id=?2",
        params![session_id, message_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    tx.execute(
        "UPDATE session_v2 SET time_updated=MAX(time_updated,?1) WHERE id=?2",
        params![now_ms, session_id],
    )?;
    tx.commit()
}

pub fn delete_sessions(conn: &Connection, ids: &[String]) -> rusqlite::Result<usize> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn.unchecked_transaction()?;
    let mut deleted = 0;
    for id in ids {
        tx.execute("DELETE FROM session_part WHERE session_id=?1", [id])?;
        tx.execute("DELETE FROM session_message WHERE session_id=?1", [id])?;
        deleted += tx.execute("DELETE FROM session_v2 WHERE id=?1", [id])?;
    }
    tx.commit()?;
    if deleted == 0 {
        Err(rusqlite::Error::QueryReturnedNoRows)
    } else {
        Ok(deleted)
    }
}

fn backup_prefix(db_path: &Path) -> String {
    format!(
        "{}.bak-",
        db_path.file_name().and_then(|n| n.to_str()).unwrap_or("opencode.db")
    )
}

pub fn list_backups(db_path: &Path) -> std::io::Result<Vec<BackupFile>> {
    let prefix = backup_prefix(db_path);
    let Some(dir) = db_path.parent() else {
        return Ok(Vec::new());
    };
    let mut backups = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.metadata()?;
        if name.starts_with(&prefix) && meta.is_file() {
            backups.push(BackupFile {
                path: entry.path(),
                name,
                size: meta.len(),
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
    backups.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.name.cmp(&a.name))
    });
    Ok(backups)
}

pub fn prune_backups(db_path: &Path, keep: usize) -> std::io::Result<usize> {
    if keep == 0 {
        return Ok(0);
    }
    let backups = list_backups(db_path)?;
    let mut removed = 0;
    for backup in backups.into_iter().skip(keep) {
        delete_backup(db_path, &backup.path)?;
        removed += 1;
    }
    Ok(removed)
}

pub fn delete_all_backups(db_path: &Path) -> std::io::Result<usize> {
    let backups = list_backups(db_path)?;
    let mut removed = 0;
    for backup in backups {
        delete_backup(db_path, &backup.path)?;
        removed += 1;
    }
    Ok(removed)
}

pub fn delete_backup(db_path: &Path, path: &Path) -> std::io::Result<()> {
    let valid = path.parent() == db_path.parent()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(&backup_prefix(db_path)))
        && path.is_file();
    if !valid {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Not a backup of the active database.",
        ));
    }
    std::fs::remove_file(path)
}

pub fn load_messages(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<MessageItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, type, seq, time_created, \
         CASE WHEN json_valid(data) = 1 THEN CAST(json_extract(data, '$.time.created') AS INTEGER) END, \
         CASE WHEN json_valid(data) = 1 THEN COALESCE(CAST(json_extract(data, '$.text') AS TEXT), '') END, \
         CASE WHEN json_valid(data) = 1 THEN COALESCE(CAST(json_extract(data, '$.summary') AS TEXT), '') END, \
         CASE WHEN json_valid(data) = 1 THEN COALESCE(CAST(json_extract(data, '$.outcome') AS TEXT), '') END, \
         json_valid(data) \
         FROM session_message WHERE session_id = ?1 ORDER BY seq ASC, time_created ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![session_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, Option<i64>>(8)?,
        ))
    })?;

    let mut messages = Vec::new();
    let mut session_parts = None;
    for row in rows {
        let Ok((id, mtype, seq, time_created, created, text, summary, outcome, valid)) = row else {
            continue;
        };
        if valid != Some(1) {
            continue;
        }
        let created_ms = created.unwrap_or(time_created);
        let text = text.unwrap_or_default();
        let summary = summary.unwrap_or_default();
        let outcome = outcome.unwrap_or_else(|| "unknown".to_string());

        let parts = match mtype.as_str() {
            "user" => vec![PartItem {
                ordinal: -1,
                kind: "text".into(),
                editable: true,
                text,
            }],
            "system" | "synthetic" => vec![PartItem {
                ordinal: -1,
                kind: "text".into(),
                editable: false,
                text,
            }],
            "compaction" => vec![PartItem {
                ordinal: -1,
                kind: "summary".into(),
                editable: true,
                text: summary,
            }],
            "idle" => vec![PartItem {
                ordinal: -1,
                kind: "idle".into(),
                editable: false,
                text: format!("status: {outcome}"),
            }],
            "assistant" => {
                // The message cursor keeps both reads on the same SQLite snapshot.
                if session_parts.is_none() {
                    session_parts = Some(load_parts(conn, session_id)?);
                }
                session_parts
                    .as_mut()
                    .and_then(|map| map.remove(&id))
                    .unwrap_or_default()
            }
            _ => continue,
        };
        if parts.is_empty() {
            continue;
        }
        messages.push(MessageItem {
            id,
            seq,
            role: mtype,
            created_ms,
            parts,
        });
    }
    Ok(messages)
}

fn load_parts(
    conn: &Connection,
    session_id: &str,
) -> rusqlite::Result<HashMap<String, Vec<PartItem>>> {
    let mut stmt = conn.prepare(
        "SELECT ordinal, type, \
         CASE WHEN json_valid(data) = 1 THEN COALESCE(CAST(json_extract(data, '$.text') AS TEXT), '') END, \
         CASE WHEN json_valid(data) = 1 THEN COALESCE(CAST(json_extract(data, '$.name') AS TEXT), '') END, \
         CASE WHEN json_valid(data) = 1 THEN COALESCE(CAST(json_extract(data, '$.state.status') AS TEXT), '') END, \
         json_valid(data), message_id \
         FROM session_part WHERE session_id = ?1 AND message_id IN \
         (SELECT id FROM session_message WHERE session_id = ?1 AND type = 'assistant') \
         ORDER BY message_id, ordinal",
    )?;
    let rows = stmt.query_map(params![session_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<i64>>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;

    let mut parts = HashMap::<String, Vec<PartItem>>::new();
    for row in rows {
        let Ok((ordinal, ptype, text, name, status, valid, id)) = row else {
            continue;
        };
        if valid != Some(1) {
            continue;
        }
        let text = text.unwrap_or_default();
        let (kind, editable, text) = match ptype.as_str() {
            "text" => ("text".to_string(), true, text),
            "reasoning" => ("reasoning".to_string(), true, text),
            "tool" => {
                let name = name
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| "tool".to_string());
                let status = status.unwrap_or_default();
                let text = if status.trim().is_empty() {
                    format!("tool: {name}")
                } else {
                    format!("tool: {name} ({status})")
                };
                ("tool".to_string(), false, text)
            }
            other => (other.to_string(), false, text),
        };
        parts.entry(id).or_default().push(PartItem {
            ordinal,
            kind,
            editable,
            text,
        });
    }
    Ok(parts)
}

pub(crate) fn fold_turkish(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            'İ' => out.push('i'),
            'I' => out.push('ı'),
            _ => out.extend(ch.to_lowercase()),
        }
    }
    out
}

pub fn filter_sessions(sessions: &[SessionSummary], query: &str) -> Vec<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (0..sessions.len()).collect();
    }
    let q_turkish = fold_turkish(trimmed);
    let q_plain = trimmed.to_lowercase();
    sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            fold_turkish(&s.title).contains(&q_turkish)
                || fold_turkish(&s.directory).contains(&q_turkish)
                || fold_turkish(&s.id).contains(&q_turkish)
                || s.title.to_lowercase().contains(&q_plain)
                || s.directory.to_lowercase().contains(&q_plain)
                || s.id.to_lowercase().contains(&q_plain)
        })
        .map(|(index, _)| index)
        .collect()
}

pub fn backup_database(conn: &Connection, backup_path: &Path) -> rusqlite::Result<()> {
    use rusqlite::backup::StepResult;
    // Two editor instances can choose the same timestamp. Only the winner owns this file.
    std::fs::File::create_new(backup_path).map_err(undo_io_error)?;
    let result = (|| {
        let mut dest = Connection::open(backup_path)?;
        dest.busy_timeout(Duration::from_millis(1000))?;
        dest.execute_batch("PRAGMA synchronous = FULL;")?;
        let backup = rusqlite::backup::Backup::new(conn, &mut dest)?;
        let deadline = std::time::Instant::now() + Duration::from_millis(5000);
        loop {
            match backup.step(-1)? {
                StepResult::Done => break,
                StepResult::Busy | StepResult::Locked | StepResult::More => {
                    if std::time::Instant::now() >= deadline {
                        return Err(rusqlite::Error::SqliteFailure(
                            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                            None,
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    return Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
                        None,
                    ));
                }
            }
        }
        drop(backup);
        let check: String = dest.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                Some("Backup integrity check failed".into()),
            ));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(backup_path);
    }
    result
}

pub fn unique_backup_path(
    db_path: &Path,
    now: chrono::DateTime<chrono::Local>,
) -> std::path::PathBuf {
    let base = backup_path_for(db_path, now);
    if !base.exists() {
        return base;
    }
    let base_name = base
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("opencode.db.bak")
        .to_string();
    for counter in 1..=9999 {
        let candidate = base.with_file_name(format!("{base_name}-{counter}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base.with_file_name(format!("{base_name}-{}", now.timestamp_millis()))
}

pub fn friendly_error(err: &rusqlite::Error) -> String {
    match err {
        rusqlite::Error::InvalidPath(path) => {
            format!("Database file not found: {}", path.display())
        }
        rusqlite::Error::InvalidQuery => {
            "This record cannot be edited (read-only or incompatible type).".to_string()
        }
        rusqlite::Error::QueryReturnedNoRows => {
            "Record not found (it may have been deleted or changed).".to_string()
        }
        rusqlite::Error::SqliteFailure(e, message) => {
            let raw = message.as_deref().unwrap_or("");
            if raw == "Backup integrity check failed" {
                return "SQLite could not verify the backup.".into();
            }
            if raw.contains("no such table") || raw.contains("no such column") {
                return "Database schema differs from the expected one (required table/column is missing)."
                    .to_string();
            }
            match e.code {
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked => {
                    "The database is busy; if OpenCode is writing, try again shortly.".to_string()
                }
                rusqlite::ErrorCode::ReadOnly => {
                    "The database is read-only; write permission is missing.".to_string()
                }
                rusqlite::ErrorCode::DatabaseCorrupt => {
                    "Database or record data is corrupt (JSON could not be read).".to_string()
                }
                rusqlite::ErrorCode::CannotOpen => "Could not open the database.".to_string(),
                rusqlite::ErrorCode::PermissionDenied => {
                    "Access to the database is denied.".to_string()
                }
                rusqlite::ErrorCode::DiskFull => {
                    "The disk is full; the change could not be saved.".to_string()
                }
                rusqlite::ErrorCode::SystemIoFailure => {
                    "Could not write file (undo record or disk error).".to_string()
                }
                _ => "Unexpected database error.".to_string(),
            }
        }
        _ => "Unexpected database error.".to_string(),
    }
}

#[cfg(test)]
pub fn update_text(
    conn: &Connection,
    target: &TextTarget,
    new_text: &str,
    now_ms: i64,
) -> rusqlite::Result<()> {
    update_text_impl(conn, target, new_text, now_ms, None, None)
}

#[cfg(test)]
pub fn update_text_with_undo(
    conn: &Connection,
    db_path: &Path,
    target: &TextTarget,
    new_text: &str,
    now_ms: i64,
) -> rusqlite::Result<std::path::PathBuf> {
    update_text_impl(conn, target, new_text, now_ms, Some(db_path), None)?;
    Ok(undo_log_path(db_path))
}

pub fn save_draft(
    conn: &Connection,
    path: &Path,
    target: &TextTarget,
    original: &str,
    replacement: &str,
    now: i64,
) -> rusqlite::Result<()> {
    update_text_impl(conn, target, replacement, now, Some(path), Some(original))
}

pub fn undo_log_path(db_path: &Path) -> std::path::PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("opencode.db");
    db_path.with_file_name(format!("{file_name}.undo.jsonl"))
}

pub(crate) struct PendingUndo {
    target: TextTarget,
    kind: String,
    time_ms: i64,
    old_value: String,
}

pub(crate) fn commit_undos(db_path: &Path, entries: &[PendingUndo]) {
    let _ = std::fs::remove_file(undo_log_path(db_path));
    for entry in entries {
        let _ = append_undo_entry(
            db_path,
            entry.time_ms,
            &entry.target,
            &entry.kind,
            &entry.old_value,
        );
    }
}

fn update_text_impl(
    conn: &Connection,
    target: &TextTarget,
    new_text: &str,
    now_ms: i64,
    undo_db: Option<&Path>,
    expected: Option<&str>,
) -> rusqlite::Result<()> {
    let db_path = undo_db
        .map(Path::to_path_buf)
        .or_else(|| conn.path().map(PathBuf::from));
    let stamps = db_path.as_deref().map(capture_stamps);
    let _ = conn.execute_batch("PRAGMA secure_delete=ON;");
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let pending = update_text_in_tx(&tx, target, new_text, now_ms, expected)?;
    tx.commit()?;
    if let Some(db) = undo_db {
        commit_undos(db, &pending);
    }
    if let Some(stamps) = stamps {
        finish_write(conn, &stamps);
    }
    Ok(())
}

pub(crate) fn update_text_in_tx(
    tx: &Transaction<'_>,
    target: &TextTarget,
    new_text: &str,
    now_ms: i64,
    expected: Option<&str>,
) -> rusqlite::Result<Vec<PendingUndo>> {
    let mut pending = Vec::new();
    match target {
        TextTarget::UserMessage { message_id } => {
            let (mtype, raw): (String, String) = tx.query_row(
                "SELECT type, data FROM session_message WHERE id = ?1",
                params![message_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if mtype != "user" {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let (serialized, old_value) =
                replace_field_getting_old(&raw, "text", new_text, expected)?;
            let changed = tx.execute(
                "UPDATE session_message SET data = ?1 WHERE id = ?2 AND type = 'user'",
                params![serialized, message_id],
            )?;
            if changed != 1 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            pending.push(PendingUndo {
                target: target.clone(),
                kind: mtype,
                time_ms: now_ms,
                old_value,
            });
        }
        TextTarget::AssistantPart {
            message_id,
            ordinal,
        } => {
            let (ptype, raw): (String, String) = tx.query_row(
                "SELECT type, data FROM session_part WHERE message_id = ?1 AND ordinal = ?2",
                params![message_id, ordinal],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if ptype != "text" && ptype != "reasoning" {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let (serialized, old_value) =
                replace_field_getting_old(&raw, "text", new_text, expected)?;
            let changed = tx.execute(
                "UPDATE session_part SET data = ?1 \
                 WHERE message_id = ?2 AND ordinal = ?3 AND type IN ('text', 'reasoning')",
                params![serialized, message_id, ordinal],
            )?;
            if changed != 1 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            pending.push(PendingUndo {
                target: target.clone(),
                kind: ptype,
                time_ms: now_ms,
                old_value,
            });
        }
        TextTarget::CompactionSummary { message_id } => {
            let (mtype, raw): (String, String) = tx.query_row(
                "SELECT type, data FROM session_message WHERE id = ?1",
                params![message_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if mtype != "compaction" {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let (serialized, old_value) =
                replace_field_getting_old(&raw, "summary", new_text, expected)?;
            let changed = tx.execute(
                "UPDATE session_message SET data = ?1 WHERE id = ?2 AND type = 'compaction'",
                params![serialized, message_id],
            )?;
            if changed != 1 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            pending.push(PendingUndo {
                target: target.clone(),
                kind: mtype,
                time_ms: now_ms,
                old_value,
            });
        }
    }
    Ok(pending)
}

fn corrupt_json_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
        None,
    )
}

fn replace_field_getting_old(
    raw: &str,
    field: &str,
    new_value: &str,
    expected: Option<&str>,
) -> rusqlite::Result<(String, String)> {
    let data: Value = serde_json::from_str(raw).map_err(|_| corrupt_json_error())?;
    let obj = data.as_object().ok_or_else(corrupt_json_error)?;
    let old_value = obj
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if expected.is_some_and(|s| s != old_value) {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    if obj.get(field).and_then(Value::as_str) == Some(new_value) {
        return Ok((raw.to_string(), old_value));
    }
    let (span, closing) = field_span(raw, field);
    if let Some((start, end)) = span {
        let mut out = String::with_capacity(raw.len() + new_value.len());
        out.push_str(&raw[..start]);
        out.push_str(&encode_string(new_value, &raw[start..end]));
        out.push_str(&raw[end..]);
        return Ok((out, old_value));
    }
    let Some((close, members)) = closing else {
        return Err(corrupt_json_error());
    };
    let insert_at = raw[..close].trim_end().len();
    let mut out = String::with_capacity(raw.len() + new_value.len() + field.len() + 5);
    out.push_str(&raw[..insert_at]);
    if members {
        out.push(',');
    }
    out.push('"');
    out.push_str(field);
    out.push_str("\":");
    out.push_str(&encode_string(new_value, ""));
    out.push_str(&raw[insert_at..]);
    Ok((out, old_value))
}

fn json_string_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn skip_json_value(bytes: &[u8], mut i: usize) -> Option<usize> {
    if bytes.get(i) == Some(&b'"') {
        return json_string_end(bytes, i);
    }
    if matches!(bytes.get(i), Some(b'{' | b'[')) {
        let mut depth = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => i = json_string_end(bytes, i)?,
                b'{' | b'[' => {
                    depth += 1;
                    i += 1;
                }
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    i += 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => i += 1,
            }
        }
        return None;
    }
    while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t')
    {
        i += 1;
    }
    Some(i)
}

fn field_span(raw: &str, field: &str) -> (Option<(usize, usize)>, Option<(usize, bool)>) {
    let bytes = raw.as_bytes();
    let Some(mut i) = bytes.iter().position(|b| !b.is_ascii_whitespace()) else {
        return (None, None);
    };
    if bytes.get(i) != Some(&b'{') {
        return (None, None);
    }
    i += 1;
    let mut found = None;
    let mut members = false;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b'}') {
            return (found, Some((i, members)));
        }
        let Some(key_end) = json_string_end(bytes, i) else {
            return (found, None);
        };
        let Ok(key) = serde_json::from_str::<String>(&raw[i..key_end]) else {
            return (found, None);
        };
        members = true;
        i = key_end;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b':') {
            return (found, None);
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        let Some(end) = skip_json_value(bytes, start) else {
            return (found, None);
        };
        if key == field {
            found = Some((start, end));
        }
        i = end;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        match bytes.get(i) {
            Some(b',') => i += 1,
            Some(b'}') => return (found, Some((i, members))),
            _ => return (found, None),
        }
    }
}

fn encode_string(value: &str, original: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    let esc_unicode = original.contains("\\u");
    let esc_slash = original.contains("\\/");
    let upper = original
        .as_bytes()
        .windows(6)
        .any(|w| w[0] == b'\\' && w[1] == b'u' && w[2..6].iter().any(u8::is_ascii_uppercase));
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if esc_slash => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = if upper {
                    write!(out, "\\u{:04X}", c as u32)
                } else {
                    write!(out, "\\u{:04x}", c as u32)
                };
            }
            c if esc_unicode && !c.is_ascii() => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = if upper {
                        write!(out, "\\u{unit:04X}")
                    } else {
                        write!(out, "\\u{unit:04x}")
                    };
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn append_undo_entry(
    db_path: &Path,
    now_ms: i64,
    target: &TextTarget,
    record_type: &str,
    old_value: &str,
) -> rusqlite::Result<()> {
    let (table, id, ordinal, field) = match target {
        TextTarget::UserMessage { message_id } => ("session_message", message_id, None, "text"),
        TextTarget::CompactionSummary { message_id } => {
            ("session_message", message_id, None, "summary")
        }
        TextTarget::AssistantPart {
            message_id,
            ordinal,
        } => ("session_part", message_id, Some(*ordinal), "text"),
    };
    let entry = UndoEntry {
        key: history_key(db_path),
        time_ms: now_ms,
        table,
        id: id.clone(),
        ordinal,
        kind: record_type.to_string(),
        field,
        old_value: old_value.to_string(),
    };
    let size = entry.old_value.len() + 256;
    let queue = history_queue();
    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
    guard.0.push_back(entry);
    guard.1 += size;
    while guard.1 > HISTORY_LIMIT && guard.0.len() > 1 {
        if let Some(old) = guard.0.pop_front() {
            guard.1 = guard.1.saturating_sub(old.old_value.len() + 256);
        }
    }
    Ok(())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

pub(crate) fn capture_stamps(db_path: &Path) -> Vec<(PathBuf, SystemTime)> {
    let paths = [
        db_path.to_path_buf(),
        sidecar(db_path, "-wal"),
        sidecar(db_path, "-shm"),
    ];
    paths
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).ok()?.modified().ok()?;
            Some((p, modified))
        })
        .collect()
}

pub(crate) fn finish_write(conn: &Connection, stamps: &[(PathBuf, SystemTime)]) {
    let _ = conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS));
    for _ in 0..3 {
        let result: rusqlite::Result<(i64, i64, i64)> = conn.query_row(
            "PRAGMA wal_checkpoint(TRUNCATE)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        );
        if matches!(result, Ok((0, log, _)) if log <= 0) {
            break;
        }
        let _ = conn.busy_timeout(Duration::from_millis(250));
        std::thread::sleep(Duration::from_millis(20));
    }
    for (path, modified) in stamps {
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(*modified);
        }
    }
}

fn undo_io_error(error: std::io::Error) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
        Some(error.to_string()),
    )
}

pub fn backup_path_for(db_path: &Path, now: chrono::DateTime<chrono::Local>) -> std::path::PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("opencode.db");
    db_path.with_file_name(format!("{file_name}.bak-{}", now.format("%Y%m%d-%H%M%S")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use rusqlite::{Connection, params};
    use serde_json::Value;
    use std::path::PathBuf;
    use tempfile::{TempDir, tempdir};

    const SCHEMA: &str = r#"
        CREATE TABLE session_v2 (
            id TEXT PRIMARY KEY,
            title TEXT,
            directory TEXT,
            parent_id TEXT,
            agent TEXT,
            model TEXT,
            cost REAL DEFAULT 0,
            tokens_input INTEGER DEFAULT 0,
            tokens_output INTEGER DEFAULT 0,
            tokens_reasoning INTEGER DEFAULT 0,
            time_updated INTEGER NOT NULL,
            time_created INTEGER NOT NULL DEFAULT 0,
            time_busy INTEGER,
            time_idle INTEGER
        );
        CREATE TABLE session_message (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            type TEXT NOT NULL,
            seq INTEGER NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL
        );
        CREATE TABLE session_part (
            message_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            type TEXT NOT NULL,
            call_id TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL,
            PRIMARY KEY (message_id, ordinal)
        );
    "#;

    struct Fixture {
        _dir: TempDir,
        path: PathBuf,
        conn: Connection,
    }

    fn fixture() -> Fixture {
        let dir = tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        Fixture {
            _dir: dir,
            path,
            conn,
        }
    }

    fn add_session(conn: &Connection, id: &str, title: &str, directory: &str, updated: i64) {
        conn.execute(
            "INSERT INTO session_v2 (id, title, directory, time_updated) VALUES (?1, ?2, ?3, ?4)",
            params![id, title, directory, updated],
        )
        .unwrap();
    }

    fn summary(id: &str, title: &str, directory: &str, updated_ms: i64) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: title.into(),
            directory: directory.into(),
            updated_ms,
            created_ms: 0,
            parent_id: None,
            busy: false,
            agent: String::new(),
            model: String::new(),
            cost: 0.0,
            tokens_input: 0,
            tokens_output: 0,
            tokens_reasoning: 0,
        }
    }

    fn add_message(conn: &Connection, id: &str, session: &str, mtype: &str, seq: i64, data: &str) {
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?5)",
            params![id, session, mtype, seq, data],
        )
        .unwrap();
    }

    fn add_part(
        conn: &Connection,
        message: &str,
        session: &str,
        ordinal: i64,
        ptype: &str,
        data: &str,
    ) {
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, time_created, time_updated, data) \
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?5)",
            params![message, session, ordinal, ptype, data],
        )
        .unwrap();
    }

    fn message_data(conn: &Connection, id: &str) -> Value {
        let data: String = conn
            .query_row(
                "SELECT data FROM session_message WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&data).unwrap()
    }

    fn part_data(conn: &Connection, message: &str, ordinal: i64) -> Value {
        let data: String = conn
            .query_row(
                "SELECT data FROM session_part WHERE message_id = ?1 AND ordinal = ?2",
                params![message, ordinal],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&data).unwrap()
    }

    #[test]
    fn session_load_batch() {
        let f = fixture();
        let c = &f.conn;
        c.execute_batch("BEGIN").unwrap();
        for i in 0..1000 {
            let id = format!("a{i}");
            add_message(c, &id, "s", "assistant", i, "{}");
            add_part(c, &id, "s", 1, "text", r#"{"text":"reply"}"#);
            add_part(c, &id, "s", 0, "reasoning", r#"{"text":"thought"}"#);
        }
        c.execute_batch("COMMIT").unwrap();
        let mut samples = vec![];
        for _ in 0..7 {
            let start = std::time::Instant::now();
            let messages = load_messages(c, "s").unwrap();
            samples.push(start.elapsed());
            assert_eq!(messages.len(), 1000);
            assert_eq!(messages[999].parts[0].text, "thought");
        }
        samples.sort();
        eprintln!("1000 messages, 2000 parts: median {:?}", samples[3]);
        add_part(c, "a0", "other", 2, "text", r#"{"text":"unrelated"}"#);
        assert_eq!(load_messages(c, "s").unwrap()[0].parts.len(), 2);
    }

    #[test]
    fn delete_sessions_removes_only_the_selected_sessions_and_their_rows() {
        let f = fixture();
        add_session(&f.conn, "s1", "Bir", "C:/a", 100);
        add_session(&f.conn, "s2", "İki", "C:/b", 300);
        add_message(&f.conn, "m1", "s1", "user", 1, "{}");
        add_message(&f.conn, "m2", "s2", "user", 1, "{}");
        add_part(&f.conn, "m1", "s1", 0, "text", "{}");
        add_part(&f.conn, "m2", "s2", 0, "text", "{}");

        assert_eq!(delete_sessions(&f.conn, &["s1".into()]).unwrap(), 1);

        assert_eq!(
            list_sessions(&f.conn)
                .unwrap()
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["s2"]
        );
        let count = |table: &str, column: &str| -> i64 {
            f.conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE {column}='s1'"),
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(count("session_message", "session_id"), 0);
        assert_eq!(count("session_part", "session_id"), 0);
        assert_eq!(load_messages(&f.conn, "s2").unwrap().len(), 1);
        assert!(delete_sessions(&f.conn, &["s1".into()]).is_err());
    }

    #[test]
    fn lists_and_deletes_only_matching_backup_files() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        std::fs::write(&db, "active").unwrap();
        let old = dir.path().join("opencode.db.bak-20260101-100000");
        let new = dir.path().join("opencode.db.bak-20260102-100000-1");
        let unrelated = dir.path().join("other.db.bak-20260102-100000");
        let note = dir.path().join("notes.txt");
        std::fs::write(&old, "abc").unwrap();
        std::fs::write(&new, "12345").unwrap();
        std::fs::write(&unrelated, "x").unwrap();
        std::fs::write(&note, "x").unwrap();
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(base)
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&new)
            .unwrap()
            .set_modified(base + Duration::from_secs(10))
            .unwrap();

        let backups = list_backups(&db).unwrap();
        assert_eq!(
            backups.iter().map(|b| (b.name.as_str(), b.size)).collect::<Vec<_>>(),
            [
                ("opencode.db.bak-20260102-100000-1", 5),
                ("opencode.db.bak-20260101-100000", 3),
            ]
        );
        delete_backup(&db, &old).unwrap();
        assert!(!old.exists());
        assert!(delete_backup(&db, &new).is_ok());
        assert!(!new.exists());
        assert!(delete_backup(&db, &db).is_err());
        assert!(delete_backup(&db, &unrelated).is_err());
        assert!(delete_backup(&db, &note).is_err());
        assert!(db.exists() && unrelated.exists() && note.exists());
    }

    #[test]
    fn delete_all_backups_removes_only_matching_files() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        std::fs::write(&db, "active").unwrap();
        let old = dir.path().join("opencode.db.bak-20260101-100000");
        let new = dir.path().join("opencode.db.bak-20260102-100000-1");
        let unrelated = dir.path().join("other.db.bak-20260102-100000");
        let note = dir.path().join("notes.txt");
        for path in [&old, &new, &unrelated, &note] {
            std::fs::write(path, "x").unwrap();
        }
        assert_eq!(delete_all_backups(&db).unwrap(), 2);
        assert!(!old.exists() && !new.exists());
        assert!(db.exists() && unrelated.exists() && note.exists());
        assert_eq!(delete_all_backups(&db).unwrap(), 0);
    }

    #[test]
    fn checkpoint_waits_for_reader_then_truncates_wal() {
        let f = fixture();
        f.conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"eski"}"#);
        let reader = Connection::open(&f.path).unwrap();
        reader.execute_batch("BEGIN; SELECT COUNT(*) FROM session_message;").unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            reader.execute_batch("ROLLBACK;").unwrap();
        });
        let started = std::time::Instant::now();
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        update_text(&f.conn, &target, "yeni", 1).unwrap();
        release.join().unwrap();
        assert!(started.elapsed() >= std::time::Duration::from_millis(100));
        let wal_len = std::fs::metadata(sidecar(&f.path, "-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
        assert_eq!(wal_len, 0);
    }

    #[test]
    fn prune_backups_keeps_the_newest_files() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        std::fs::write(&db, "active").unwrap();
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        for i in 0..3 {
            let path = dir.path().join(format!("opencode.db.bak-2026010{}-100000", i + 1));
            std::fs::write(&path, "x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(base + Duration::from_secs(i * 10))
                .unwrap();
        }
        assert_eq!(prune_backups(&db, 0).unwrap(), 0);
        assert_eq!(list_backups(&db).unwrap().len(), 3);
        assert_eq!(prune_backups(&db, 2).unwrap(), 1);
        let names: Vec<_> = list_backups(&db)
            .unwrap()
            .into_iter()
            .map(|b| b.name)
            .collect();
        assert_eq!(
            names,
            [
                "opencode.db.bak-20260103-100000",
                "opencode.db.bak-20260102-100000"
            ]
        );
    }

    #[test]
    fn session_metadata_busy_parent_rename_and_message_delete() {
        let f = fixture();
        add_session(&f.conn, "s1", "Old", "C:/a", 100);
        add_session(&f.conn, "s2", "Child", "C:/b", 200);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"hi"}"#);
        add_message(&f.conn, "a1", "s1", "assistant", 2, "{}");
        add_part(&f.conn, "a1", "s1", 0, "text", r#"{"text":"reply"}"#);
        f.conn
            .execute(
                "UPDATE session_v2 SET parent_id='s1', agent='build', model='{\"id\":\"m1\"}', \
                 cost=0.25, tokens_input=10, tokens_output=20, tokens_reasoning=5, \
                 time_busy=200, time_idle=100 WHERE id='s2'",
                [],
            )
            .unwrap();
        f.conn
            .execute(
                "UPDATE session_v2 SET time_busy=100, time_idle=200 WHERE id='s1'",
                [],
            )
            .unwrap();

        let sessions = list_sessions(&f.conn).unwrap();
        let s2 = sessions.iter().find(|s| s.id == "s2").unwrap();
        assert!(s2.busy);
        assert_eq!(s2.parent_id.as_deref(), Some("s1"));
        assert_eq!(s2.agent, "build");
        assert_eq!(s2.model, "{\"id\":\"m1\"}");
        assert_eq!(s2.cost, 0.25);
        assert_eq!(s2.tokens_output, 20);
        assert!(!sessions.iter().find(|s| s.id == "s1").unwrap().busy);

        rename_session(&f.conn, "s1", "Renamed", 500).unwrap();
        assert_eq!(list_sessions(&f.conn).unwrap().iter().find(|s| s.id == "s1").unwrap().title, "Renamed");
        assert!(rename_session(&f.conn, "missing", "x", 1).is_err());

        delete_message(&f.conn, "s1", "a1", 600).unwrap();
        assert_eq!(load_messages(&f.conn, "s1").unwrap().len(), 1);
        let parts: i64 = f
            .conn
            .query_row("SELECT COUNT(*) FROM session_part WHERE message_id='a1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(parts, 0);
        assert!(delete_message(&f.conn, "s1", "missing", 1).is_err());
    }

    #[test]
    fn lists_sessions_newest_first() {
        let f = fixture();
        add_session(&f.conn, "s1", "Bir", "C:/a", 100);
        add_session(&f.conn, "s2", "İki", "C:/b", 300);
        add_session(&f.conn, "s3", "Üç", "C:/c", 200);

        let sessions = list_sessions(&f.conn).unwrap();

        let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["s2", "s3", "s1"]);
        assert_eq!(sessions[0].title, "İki");
        assert_eq!(sessions[0].directory, "C:/b");
        assert_eq!(sessions[0].updated_ms, 300);
    }

    #[test]
    fn filter_sessions_matches_title_or_directory_ignoring_case() {
        let sessions = vec![
            summary("a", "Alpha Proje", "C:/work", 3),
            summary("b", "Beta", "C:/Projects/ALPHA", 2),
            summary("c", "Gamma", "D:/other", 1),
        ];

        let ids = |q: &str| -> Vec<String> {
            filter_sessions(&sessions, q)
                .into_iter()
                .map(|i| sessions[i].id.clone())
                .collect()
        };

        assert_eq!(ids("alpha"), vec!["a", "b"]);
        assert_eq!(ids("GAMMA"), vec!["c"]);
        assert_eq!(ids(""), vec!["a", "b", "c"]);
        assert!(ids("yok-boyle-bir-sey").is_empty());
    }

    #[test]
    fn filter_sessions_handles_turkish_dotted_and_dotless_i() {
        let sessions = vec![
            summary("d", "İki Proje", "C:/x", 2),
            summary("e", "Işık", "D:/y", 1),
        ];
        let ids = |q: &str| -> Vec<String> {
            filter_sessions(&sessions, q)
                .into_iter()
                .map(|i| sessions[i].id.clone())
                .collect()
        };

        assert_eq!(ids("iki"), vec!["d"]);
        assert_eq!(ids("İKİ"), vec!["d"]);
        assert_eq!(ids("ışık"), vec!["e"]);
        assert_eq!(ids("IŞIK"), vec!["e"]);
        assert_eq!(ids("işık"), vec!["e"]);
    }

    #[test]
    fn loads_user_and_assistant_text_parts() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "u1",
            "s1",
            "user",
            1,
            r#"{"time":{"created":1700},"text":"Merhaba dünya","files":[]}"#,
        );
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            2,
            r#"{"time":{"created":1800},"content":[],"finish":"stop"}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            0,
            "reasoning",
            r#"{"type":"reasoning","text":"düşünce","time":{"created":1801}}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            1,
            "text",
            r#"{"type":"text","text":"yanıt metni","native":{"x":1}}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            2,
            "tool",
            r#"{"type":"tool","name":"shell","state":{"status":"completed"}}"#,
        );

        let messages = load_messages(&f.conn, "s1").unwrap();

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].id, "u1");
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].created_ms, 1700);
        assert_eq!(messages[0].parts.len(), 1);
        assert!(messages[0].parts[0].editable);
        assert_eq!(messages[0].parts[0].kind, "text");
        assert_eq!(messages[0].parts[0].text, "Merhaba dünya");

        assert_eq!(messages[1].id, "a1");
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].created_ms, 1800);
        assert_eq!(messages[1].parts.len(), 3);
        assert_eq!(messages[1].parts[0].kind, "reasoning");
        assert!(messages[1].parts[0].editable);
        assert_eq!(messages[1].parts[0].text, "düşünce");
        assert_eq!(messages[1].parts[1].ordinal, 1);
        assert_eq!(messages[1].parts[1].kind, "text");
        assert!(messages[1].parts[1].editable);
        assert_eq!(messages[1].parts[1].text, "yanıt metni");
        assert_eq!(messages[1].parts[2].kind, "tool");
        assert!(!messages[1].parts[2].editable);
        assert!(messages[1].parts[2].text.contains("shell"));
        assert!(messages[1].parts[2].text.contains("completed"));
    }

    #[test]
    fn loads_readonly_context_and_skips_non_text_or_malformed() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "sm1",
            "s1",
            "system",
            1,
            r#"{"text":"sistem notu"}"#,
        );
        add_message(
            &f.conn,
            "c1",
            "s1",
            "compaction",
            2,
            r#"{"summary":"özet metni","status":"completed"}"#,
        );
        add_message(&f.conn, "i1", "s1", "idle", 3, r#"{"outcome":"succeeded"}"#);
        add_message(&f.conn, "bad", "s1", "user", 4, "{bozuk");
        add_message(
            &f.conn,
            "sy1",
            "s1",
            "synthetic",
            5,
            r#"{"text":"sentetik not"}"#,
        );

        let messages = load_messages(&f.conn, "s1").unwrap();

        let roles: Vec<&str> = messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, vec!["system", "compaction", "idle", "synthetic"]);
        assert_eq!(messages[0].parts[0].text, "sistem notu");
        assert_eq!(messages[1].parts[0].text, "özet metni");
        assert_eq!(messages[2].parts[0].kind, "idle");
        assert_eq!(messages[2].parts[0].text, "status: succeeded");
        assert_eq!(messages[3].parts[0].text, "sentetik not");
        assert!(!messages[0].parts[0].editable);
        assert!(messages[1].parts[0].editable);
        assert!(!messages[2].parts[0].editable);
        assert!(!messages[3].parts[0].editable);
    }

    #[test]
    fn updates_compaction_summary_and_rejects_wrong_targets() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "c1",
            "s1",
            "compaction",
            1,
            r#"{"time":{"created":10},"summary":"eski özet","status":"completed","reason":"manual"}"#,
        );
        add_message(&f.conn, "u1", "s1", "user", 2, r#"{"text":"kullanıcı"}"#);
        let target = TextTarget::CompactionSummary {
            message_id: "c1".into(),
        };
        let new_summary = "  İğüşöç yeni özet\nikinci satır  ";

        update_text(&f.conn, &target, new_summary, 777).unwrap();

        let data = message_data(&f.conn, "c1");
        assert_eq!(data["summary"], new_summary);
        assert_eq!(data["status"], "completed");
        assert_eq!(data["reason"], "manual");
        let (mtype, updated): (String, i64) = f
            .conn
            .query_row(
                "SELECT type, time_updated FROM session_message WHERE id = 'c1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(mtype, "compaction");
        assert_eq!(updated, 0);
        let messages = load_messages(&f.conn, "s1").unwrap();
        assert_eq!(messages[0].role, "compaction");
        assert_eq!(messages[0].parts[0].text, new_summary);
        assert!(messages[0].parts[0].editable);

        let user_as_summary = TextTarget::CompactionSummary {
            message_id: "u1".into(),
        };
        let missing_summary = TextTarget::CompactionSummary {
            message_id: "yok".into(),
        };
        let compaction_as_user = TextTarget::UserMessage {
            message_id: "c1".into(),
        };
        assert!(update_text(&f.conn, &user_as_summary, "x", 1).is_err());
        assert!(update_text(&f.conn, &missing_summary, "x", 1).is_err());
        assert!(update_text(&f.conn, &compaction_as_user, "x", 1).is_err());
        assert_eq!(message_data(&f.conn, "c1")["summary"], new_summary);
    }

    #[test]
    fn skips_rows_with_invalid_column_types() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"sağlam"}"#);
        f.conn
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
                 VALUES ('bad', 's1', 'user', 2, 0, 0, X'FFFE')",
                [],
            )
            .unwrap();
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            3,
            r#"{"time":{"created":5}}"#,
        );
        f.conn
            .execute(
                "INSERT INTO session_part (message_id, session_id, ordinal, type, time_created, time_updated, data) \
                 VALUES ('a1', 's1', 0, 'text', 0, 0, X'FFFE')",
                [],
            )
            .unwrap();
        add_part(
            &f.conn,
            "a1",
            "s1",
            1,
            "text",
            r#"{"type":"text","text":"sağlam parça"}"#,
        );

        let messages = load_messages(&f.conn, "s1").unwrap();

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].id, "u1");
        assert_eq!(messages[0].parts[0].text, "sağlam");
        assert_eq!(messages[1].id, "a1");
        assert_eq!(messages[1].parts.len(), 1);
        assert_eq!(messages[1].parts[0].text, "sağlam parça");
    }

    #[test]
    fn corrupt_json_save_maps_to_turkish_error() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "bad", "s1", "user", 1, "{bozuk");
        let target = TextTarget::UserMessage {
            message_id: "bad".into(),
        };

        let err = update_text(&f.conn, &target, "yeni", 1).unwrap_err();
        let message = friendly_error(&err);

        assert!(message.contains("corrupt"), "message: {message}");
        assert!(!message.contains("cannot be edited"), "message: {message}");
    }

    #[test]
    fn friendly_error_maps_sqlite_codes_to_turkish() {
        let read_only = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY),
            None,
        );
        let busy = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        );
        let schema = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            Some("no such table: session_v2".into()),
        );

        assert!(friendly_error(&read_only).contains("read-only"));
        assert!(friendly_error(&busy).contains("busy"));
        assert!(friendly_error(&schema).contains("schema"));
        assert!(!friendly_error(&schema).contains("no such table"));
    }

    #[test]
    fn empty_and_missing_session_return_empty() {
        let f = fixture();
        add_session(&f.conn, "s1", "Boş", "C:/x", 1);

        assert!(load_messages(&f.conn, "s1").unwrap().is_empty());
        assert!(load_messages(&f.conn, "olmayan").unwrap().is_empty());
    }

    #[test]
    fn loads_blank_and_turkish_text_exactly() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"  \n\t "}"#);
        add_message(
            &f.conn,
            "u2",
            "s1",
            "user",
            2,
            r#"{"text":"İğüşöç ĞÜŞİÖÇ\nikinci satır"}"#,
        );

        let messages = load_messages(&f.conn, "s1").unwrap();

        assert_eq!(messages[0].parts[0].text, "  \n\t ");
        assert_eq!(messages[1].parts[0].text, "İğüşöç ĞÜŞİÖÇ\nikinci satır");
    }

    #[test]
    fn malformed_part_is_skipped() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            1,
            r#"{"time":{"created":5}}"#,
        );
        add_part(&f.conn, "a1", "s1", 0, "reasoning", "{bozuk");
        add_part(
            &f.conn,
            "a1",
            "s1",
            1,
            "text",
            r#"{"type":"text","text":"sağlam"}"#,
        );

        let messages = load_messages(&f.conn, "s1").unwrap();

        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].parts.len(), 1);
        assert_eq!(messages[0].parts[0].ordinal, 1);
        assert_eq!(messages[0].parts[0].text, "sağlam");
    }

    // Task 3 tests
    #[test]
    fn update_user_text_preserves_fields_and_keeps_timestamps() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "u1",
            "s1",
            "user",
            7,
            r#"{"time":{"created":1700},"text":"eski","files":[{"path":"a.txt"}],"agents":[]}"#,
        );
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };

        update_text(&f.conn, &target, "yeni metin", 9999).unwrap();

        let data = message_data(&f.conn, "u1");
        assert_eq!(data["text"], "yeni metin");
        assert_eq!(data["time"]["created"], 1700);
        assert_eq!(data["files"][0]["path"], "a.txt");
        assert_eq!(data["agents"], serde_json::json!([]));
        let (mtype, seq, updated): (String, i64, i64) = f
            .conn
            .query_row(
                "SELECT type, seq, time_updated FROM session_message WHERE id = 'u1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(mtype, "user");
        assert_eq!(seq, 7);
        assert_eq!(updated, 0);
    }

    #[test]
    fn update_assistant_part_preserves_native() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            1,
            r#"{"time":{"created":5}}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            1,
            "text",
            r#"{"type":"text","text":"eski","native":{"a":1,"b":"x"}}"#,
        );
        let target = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 1,
        };

        update_text(&f.conn, &target, "yeni", 8888).unwrap();

        let data = part_data(&f.conn, "a1", 1);
        assert_eq!(data["text"], "yeni");
        assert_eq!(data["type"], "text");
        assert_eq!(data["native"], serde_json::json!({"a":1,"b":"x"}));
        let updated: i64 = f
            .conn
            .query_row(
                "SELECT time_updated FROM session_part WHERE message_id = 'a1' AND ordinal = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(updated, 0);
    }

    #[test]
    fn updates_reasoning_part_and_rejects_tool_and_non_user_targets() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"kullanıcı"}"#);
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            2,
            r#"{"time":{"created":5}}"#,
        );
        add_message(&f.conn, "sm1", "s1", "system", 3, r#"{"text":"sistem"}"#);
        add_part(
            &f.conn,
            "a1",
            "s1",
            0,
            "reasoning",
            r#"{"type":"reasoning","text":"akıl","native":{"r":1}}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            1,
            "tool",
            r#"{"type":"tool","name":"shell","state":{"status":"completed"}}"#,
        );
        let tool_before = part_data(&f.conn, "a1", 1);

        let reasoning = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 0,
        };
        let tool = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 1,
        };
        let system = TextTarget::UserMessage {
            message_id: "sm1".into(),
        };
        let assistant_as_user = TextTarget::UserMessage {
            message_id: "a1".into(),
        };

        update_text(&f.conn, &reasoning, "yeni akıl", 4242).unwrap();
        let reasoning_data = part_data(&f.conn, "a1", 0);
        assert_eq!(reasoning_data["text"], "yeni akıl");
        assert_eq!(reasoning_data["type"], "reasoning");
        assert_eq!(reasoning_data["native"], serde_json::json!({"r": 1}));
        let updated: i64 = f
            .conn
            .query_row(
                "SELECT time_updated FROM session_part WHERE message_id = 'a1' AND ordinal = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(updated, 0);

        assert!(update_text(&f.conn, &tool, "x", 1).is_err());
        assert!(update_text(&f.conn, &system, "x", 1).is_err());
        assert!(update_text(&f.conn, &assistant_as_user, "x", 1).is_err());
        assert_eq!(part_data(&f.conn, "a1", 1), tool_before);
        assert_eq!(message_data(&f.conn, "sm1")["text"], "sistem");
    }

    #[test]
    fn missing_targets_return_err() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"var"}"#);

        let missing_msg = TextTarget::UserMessage {
            message_id: "yok".into(),
        };
        let missing_part = TextTarget::AssistantPart {
            message_id: "u1".into(),
            ordinal: 9,
        };

        assert!(update_text(&f.conn, &missing_msg, "x", 1).is_err());
        assert!(update_text(&f.conn, &missing_part, "x", 1).is_err());
        assert_eq!(message_data(&f.conn, "u1")["text"], "var");
    }

    #[test]
    fn empty_blank_unicode_and_multiline_text_round_trip() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"eski"}"#);
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            2,
            r#"{"time":{"created":5}}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            0,
            "text",
            r#"{"type":"text","text":"eski"}"#,
        );
        let user = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        let part = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 0,
        };

        for text in ["", "   ", "İğüşöç ĞÜŞİÖÇ\nikinci satır\n\"tırnak\" \\"] {
            update_text(&f.conn, &user, text, 10).unwrap();
            update_text(&f.conn, &part, text, 11).unwrap();
            let msgs = load_messages(&f.conn, "s1").unwrap();
            assert_eq!(msgs[0].parts[0].text, text);
            assert_eq!(msgs[1].parts[0].text, text);
        }
    }

    #[test]
    fn locked_database_returns_error_without_changing_row() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"eski"}"#);
        f.conn
            .busy_timeout(std::time::Duration::from_millis(100))
            .unwrap();
        let locker = Connection::open(&f.path).unwrap();
        locker
            .execute_batch(
                "BEGIN IMMEDIATE; UPDATE session_message SET data = data WHERE id = 'u1';",
            )
            .unwrap();
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };

        let result = update_text(&f.conn, &target, "yeni", 1);

        assert!(result.is_err());
        locker.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(message_data(&f.conn, "u1")["text"], "eski");
    }

    #[test]
    fn raw_field_edit_preserves_json_formatting() {
        let raw = "{\n  \"time\": {\"text\": \"nested\"},\n  \"text\" : \"old \\\"x\\\" \",\n  \"files\": [{\"text\":\"y\"}],\n  \"note\": \"\\u00e9\"\n}";
        let parsed: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed["text"], "old \"x\" ");
        let new_text = "yeni\n\"tırnak\" \\ İ";
        let (out, old) = replace_field_getting_old(raw, "text", new_text, None).unwrap();
        assert_eq!(old, "old \"x\" ");
        let literal = serde_json::to_string(new_text).unwrap();
        assert_eq!(
            out,
            format!(
                "{{\n  \"time\": {{\"text\": \"nested\"}},\n  \"text\" : {literal},\n  \"files\": [{{\"text\":\"y\"}}],\n  \"note\": \"\\u00e9\"\n}}"
            )
        );
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["text"], new_text);
        assert_eq!(parsed["time"]["text"], "nested");

        let (escaped, _) =
            replace_field_getting_old(r#"{"text":"\u00e9"}"#, "text", "ş", None).unwrap();
        assert_eq!(escaped, r#"{"text":"\u015f"}"#);
        let (upper, _) =
            replace_field_getting_old(r#"{"text":"\u00E9"}"#, "text", "ş", None).unwrap();
        assert_eq!(upper, r#"{"text":"\u015F"}"#);
        let (slash, _) =
            replace_field_getting_old(r#"{"text":"a\/b"}"#, "text", "c/d", None).unwrap();
        assert_eq!(slash, r#"{"text":"c\/d"}"#);

        let (dup, old) =
            replace_field_getting_old(r#"{"text":"a","k":1,"text":"b"}"#, "text", "c", Some("b"))
                .unwrap();
        assert_eq!(old, "b");
        assert_eq!(dup, r#"{"text":"a","k":1,"text":"c"}"#);
        assert!(matches!(
            replace_field_getting_old(r#"{"text":"b"}"#, "text", "c", Some("a")),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));

        let (non_string, _) =
            replace_field_getting_old(r#"{"text":5,"k":1}"#, "text", "x", None).unwrap();
        assert_eq!(non_string, r#"{"text":"x","k":1}"#);
        let (missing, old) = replace_field_getting_old(r#"{"k":1}"#, "text", "x", None).unwrap();
        assert_eq!(old, "");
        assert_eq!(missing, r#"{"k":1,"text":"x"}"#);
        let (empty, _) = replace_field_getting_old("{\n}", "text", "x", None).unwrap();
        assert_eq!(empty, "{\"text\":\"x\"\n}");
        let (same, old) =
            replace_field_getting_old(r#"{ "text" : "aynı" }"#, "text", "aynı", None).unwrap();
        assert_eq!(old, "aynı");
        assert_eq!(same, r#"{ "text" : "aynı" }"#);
        let (escaped_key, old) =
            replace_field_getting_old(r#"{"te\u0078t":"old","z":2}"#, "text", "new", None).unwrap();
        assert_eq!(old, "old");
        assert_eq!(escaped_key, r#"{"te\u0078t":"new","z":2}"#);
    }

    #[test]
    fn edit_preserves_json_formatting_and_row_timestamps() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 111);
        let user_raw = "{\n  \"time\": {\"created\": 1700},\n  \"text\": \"eski\",\n  \"files\": [{\"path\": \"a.txt\"}]\n}";
        add_message(&f.conn, "u1", "s1", "user", 7, user_raw);
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            8,
            r#"{"time":{"created":5}}"#,
        );
        let part_raw = "{\n  \"type\": \"text\",\n  \"text\": \"eski parça\",\n  \"native\": {\"b\": 2, \"a\": 1}\n}";
        add_part(&f.conn, "a1", "s1", 0, "text", part_raw);
        f.conn
            .execute_batch(
                "UPDATE session_message SET time_created=3, time_updated=4 WHERE id='u1'; \
                 UPDATE session_part SET time_created=5, time_updated=6 WHERE message_id='a1';",
            )
            .unwrap();
        let user = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        let part = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 0,
        };

        save_draft(&f.conn, &f.path, &user, "eski", "yeni", 9999).unwrap();
        save_draft(&f.conn, &f.path, &part, "eski parça", "yeni parça", 9999).unwrap();

        let after_user: String = f
            .conn
            .query_row("SELECT data FROM session_message WHERE id='u1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(after_user, user_raw.replace("\"eski\"", "\"yeni\""));
        let after_part: String = f
            .conn
            .query_row(
                "SELECT data FROM session_part WHERE message_id='a1' AND ordinal=0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            after_part,
            part_raw.replace("\"eski parça\"", "\"yeni parça\"")
        );
        let (created, updated): (i64, i64) = f
            .conn
            .query_row(
                "SELECT time_created, time_updated FROM session_message WHERE id='u1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((created, updated), (3, 4));
        let (created, updated): (i64, i64) = f
            .conn
            .query_row(
                "SELECT time_created, time_updated FROM session_part WHERE message_id='a1' AND ordinal=0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((created, updated), (5, 6));
        let session_updated: i64 = f
            .conn
            .query_row(
                "SELECT time_updated FROM session_v2 WHERE id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(session_updated, 111);
    }

    #[test]
    fn save_checkpoints_wal_and_preserves_file_times() {
        let f = fixture();
        f.conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"eski"}"#);
        let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let paths = [
            f.path.clone(),
            sidecar(&f.path, "-wal"),
            sidecar(&f.path, "-shm"),
        ];
        let mut stamps = Vec::new();
        for path in &paths {
            if path.exists() {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .unwrap()
                    .set_modified(past)
                    .unwrap();
                stamps.push((
                    path.clone(),
                    std::fs::metadata(path).unwrap().modified().unwrap(),
                ));
            }
        }
        assert!(stamps.len() >= 2, "WAL mode should create sidecars");

        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        update_text(&f.conn, &target, "yeni", 1234).unwrap();

        for (path, modified) in &stamps {
            let actual = std::fs::metadata(path).unwrap().modified().unwrap();
            assert_eq!(actual, *modified, "mtime changed for {}", path.display());
        }
        let wal_len = std::fs::metadata(sidecar(&f.path, "-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
        assert_eq!(wal_len, 0, "WAL should be checkpointed empty");
        assert_eq!(message_data(&f.conn, "u1")["text"], "yeni");
    }

    #[test]
    fn secure_delete_scrubs_old_text_from_database_file() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        let marker = "OLD_SECRET_MARKER_9f3a7c1e";
        let long = format!("{marker}{}", "0123456789abcdef".repeat(700));
        add_message(
            &f.conn,
            "u1",
            "s1",
            "user",
            1,
            &format!(r#"{{"text":"{long}"}}"#),
        );
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };

        update_text(&f.conn, &target, "x", 1).unwrap();

        assert_eq!(message_data(&f.conn, "u1")["text"], "x");
        let flag: i64 = f
            .conn
            .query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap();
        assert_eq!(flag, 1);
        let bytes = std::fs::read(&f.path).unwrap();
        let needle = marker.as_bytes();
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle),
            "old text remained in database file"
        );
    }

    #[test]
    fn backup_rejects_existing_destination_and_failed_integrity_check() {
        let f = fixture();
        let backup = f.path.with_extension("bak");
        std::fs::write(&backup, "protected").unwrap();
        assert!(backup_database(&f.conn, &backup).is_err());
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "protected");
        f.conn.execute_batch("CREATE TABLE broken(x INTEGER CHECK(x>0)); PRAGMA ignore_check_constraints=ON; INSERT INTO broken VALUES(-1)").unwrap();
        let invalid = f.path.with_extension("invalid");
        assert!(backup_database(&f.conn, &invalid).is_err());
        assert!(!invalid.exists());
    }

    #[test]
    fn backup_creates_readable_copy_with_current_data() {
        let f = fixture();
        add_session(&f.conn, "s1", "Yedek", "C:/x", 1);
        add_message(
            &f.conn,
            "u1",
            "s1",
            "user",
            1,
            r#"{"text":"yedekteki metin"}"#,
        );
        let backup_path = f.path.with_file_name("opencode.db.bak-test");

        backup_database(&f.conn, &backup_path).unwrap();

        assert!(backup_path.exists());
        let backup = Connection::open(&backup_path).unwrap();
        let sessions = list_sessions(&backup).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "Yedek");
        let messages = load_messages(&backup, "s1").unwrap();
        assert_eq!(messages[0].parts[0].text, "yedekteki metin");
    }

    #[test]
    fn backup_path_uses_timestamped_name_next_to_database() {
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 27, 15, 4, 5)
            .single()
            .unwrap();
        let path = backup_path_for(Path::new("C:/veri/opencode.db"), now);
        assert_eq!(path.parent().unwrap(), Path::new("C:/veri"));
        assert_eq!(path.file_name().unwrap(), "opencode.db.bak-20261227-150405");
    }

    #[test]
    fn unique_backup_path_avoids_overwriting_existing_backups() {
        let f = fixture();
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 27, 15, 4, 5)
            .single()
            .unwrap();

        let first = unique_backup_path(&f.path, now);
        assert_eq!(
            first.file_name().unwrap(),
            "opencode.db.bak-20261227-150405"
        );
        std::fs::write(&first, b"x").unwrap();
        let second = unique_backup_path(&f.path, now);
        assert_eq!(
            second.file_name().unwrap(),
            "opencode.db.bak-20261227-150405-1"
        );
        std::fs::write(&second, b"x").unwrap();
        let third = unique_backup_path(&f.path, now);
        assert_eq!(
            third.file_name().unwrap(),
            "opencode.db.bak-20261227-150405-2"
        );
    }

    #[test]
    fn update_text_with_undo_appends_original_values_for_all_targets() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(
            &f.conn,
            "u1",
            "s1",
            "user",
            1,
            r#"{"text":"eski kullanıcı"}"#,
        );
        add_message(
            &f.conn,
            "a1",
            "s1",
            "assistant",
            2,
            r#"{"time":{"created":5}}"#,
        );
        add_part(
            &f.conn,
            "a1",
            "s1",
            0,
            "reasoning",
            r#"{"type":"reasoning","text":"eski düşünce","native":{"big":"x"}}"#,
        );
        add_message(
            &f.conn,
            "c1",
            "s1",
            "compaction",
            3,
            r#"{"summary":"eski özet","status":"completed"}"#,
        );
        let user = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        let reasoning = TextTarget::AssistantPart {
            message_id: "a1".into(),
            ordinal: 0,
        };
        let summary = TextTarget::CompactionSummary {
            message_id: "c1".into(),
        };

        let log_path =
            update_text_with_undo(&f.conn, &f.path, &user, "yeni kullanıcı", 10).unwrap();
        update_text_with_undo(&f.conn, &f.path, &reasoning, "yeni düşünce", 20).unwrap();
        update_text_with_undo(&f.conn, &f.path, &summary, "yeni özet", 30).unwrap();

        assert_eq!(log_path, f.path.with_file_name("opencode.db.undo.jsonl"));
        assert!(
            !log_path.exists(),
            "undo must stay out of the database folder"
        );
        assert_eq!(
            version_history(&f.path, &user),
            vec![(10, "eski kullanıcı".to_string())]
        );
        assert_eq!(
            version_history(&f.path, &reasoning),
            vec![(20, "eski düşünce".to_string())]
        );
        assert_eq!(
            version_history(&f.path, &summary),
            vec![(30, "eski özet".to_string())]
        );
        assert_eq!(message_data(&f.conn, "u1")["text"], "yeni kullanıcı");
        assert_eq!(part_data(&f.conn, "a1", 0)["text"], "yeni düşünce");
        assert_eq!(message_data(&f.conn, "c1")["summary"], "yeni özet");
    }

    #[test]
    fn open_db_rejects_missing_file_and_sets_busy_timeout() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("yok.db");
        assert!(open_db(&missing).is_err());
        assert!(!missing.exists());

        let f = fixture();
        let legacy = undo_log_path(&f.path);
        std::fs::write(&legacy, "legacy old text").unwrap();
        let conn = open_db(&f.path).unwrap();
        assert!(!legacy.exists());
        let timeout: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(timeout, 5000);
    }

    #[test]
    fn update_text_waits_for_write_lock_then_succeeds() {
        let f = fixture();
        add_session(&f.conn, "s1", "Test", "C:/x", 1);
        add_message(&f.conn, "u1", "s1", "user", 1, r#"{"text":"eski"}"#);
        f.conn
            .busy_timeout(std::time::Duration::from_millis(2000))
            .unwrap();
        let locker = Connection::open(&f.path).unwrap();
        locker
            .execute_batch(
                "BEGIN IMMEDIATE; UPDATE session_message SET data = data WHERE id = 'u1';",
            )
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            locker.execute_batch("ROLLBACK;").unwrap();
        });
        let target = TextTarget::UserMessage {
            message_id: "u1".into(),
        };
        let started = std::time::Instant::now();

        update_text(&f.conn, &target, "yeni", 1).unwrap();
        release.join().unwrap();

        assert!(started.elapsed() >= std::time::Duration::from_millis(100));
        assert_eq!(message_data(&f.conn, "u1")["text"], "yeni");
    }
}
