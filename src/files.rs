//! Serialized file operations. The worker borrows the editor's connection by
//! moving it out and returning it, preserving SQLite's connection-local delete guard.
use crate::{
    db::{self, friendly_error},
    model::MessageItem,
    transfer,
};
use rusqlite::Connection;
use std::{
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

pub enum FileTask {
    Backup,
    Json(PathBuf, Option<usize>),
    Markdown(PathBuf),
    Import(PathBuf, bool),
    Cut(PathBuf, usize),
    Delete(Vec<String>),
    DeleteMessage(String),
}

pub struct Outcome {
    pub status: String,
    pub open: Option<String>,
    pub count: Option<usize>,
    pub reload: bool,
}

fn publish(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&mut std::fs::File>) -> std::io::Result<()>,
) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("Cannot create export: {e}"))?;
    {
        let mut out = BufWriter::new(file.as_file_mut());
        write(&mut out)
            .and_then(|_| out.flush())
            .map_err(|e| format!("Cannot write export: {e}"))?;
    }
    file.as_file()
        .sync_all()
        .map_err(|e| format!("Cannot flush export: {e}"))?;
    file.persist_noclobber(path)
        .map_err(|e| format!("Choose a new file name: {}", e.error))?;
    Ok(())
}

fn backup(conn: &Connection, db_path: &Path) -> Result<PathBuf, String> {
    let dest = db::unique_backup_path(db_path, chrono::Local::now());
    db::backup_database(conn, &dest)
        .map_err(|e| format!("Backup failed; no changes made: {}", friendly_error(&e)))?;
    Ok(dest)
}

fn transcript(conn: &Connection, id: &str, path: &Path) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| friendly_error(&e))?;
    let title: String = tx
        .query_row(
            "SELECT COALESCE(NULLIF(title,''),'Conversation') FROM session_v2 WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| friendly_error(&e))?;
    let messages = db::load_messages(&tx, id).map_err(|e| friendly_error(&e))?;
    tx.commit().map_err(|e| friendly_error(&e))?;
    publish(path, |out| {
        writeln!(out, "# {}\n", title.replace(['\r', '\n'], " "))?;
        for msg in messages {
            if !matches!(msg.role.as_str(), "user" | "assistant") {
                continue;
            }
            let mut first = true;
            for part in msg
                .parts
                .iter()
                .filter(|part| part.kind == "text" && !part.text.trim().is_empty())
            {
                if first {
                    writeln!(out, "## {}\n", crate::app::role_label(&msg.role))?;
                    first = false;
                }
                writeln!(out, "{}\n", part.text)?;
            }
        }
        Ok(())
    })
}

impl FileTask {
    pub fn label(&self, backups: bool) -> &'static str {
        match self {
            Self::Backup => "Creating database backup…",
            Self::Json(..) | Self::Markdown(_) => "Exporting conversation…",
            Self::Import(..) if backups => "Checking file, backing up and importing…",
            Self::Import(..) => "Checking file and importing…",
            Self::Cut(..) if backups => "Backing up and verifying export before deletion…",
            Self::Cut(..) => "Verifying export before deletion…",
            Self::Delete(_) if backups => "Backing up and deleting sessions…",
            Self::Delete(_) => "Deleting sessions…",
            Self::DeleteMessage(_) if backups => "Backing up and deleting message…",
            Self::DeleteMessage(_) => "Deleting message…",
        }
    }

    pub fn run(
        self,
        conn: &Connection,
        db_path: &Path,
        session: Option<&str>,
        tail: &[MessageItem],
        version: Option<i64>,
        last_backup: &mut Option<PathBuf>,
        backups: bool,
    ) -> Result<Outcome, String> {
        let id = || session.ok_or("Select a session first.");
        let auto_backup = |conn: &Connection, db_path: &Path| -> Result<Option<PathBuf>, String> {
            if backups {
                backup(conn, db_path).map(Some)
            } else {
                Ok(None)
            }
        };
        let mut open = None;
        let mut count = None;
        let mut reload = false;
        let status = match self {
            Self::Backup => {
                let dest = backup(conn, db_path)?;
                let status = format!("Backup saved: {}", dest.display());
                *last_backup = Some(dest);
                status
            }
            Self::Json(path, n) => {
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|e| friendly_error(&e))?;
                let value = match n {
                    Some(n) => transfer::export_tail_json(&tx, id()?, n),
                    None => transfer::export_session_json(&tx, id()?),
                }?;
                tx.commit().map_err(|e| friendly_error(&e))?;
                publish(&path, |out| {
                    serde_json::to_writer_pretty(out, &value).map_err(std::io::Error::other)
                })?;
                format!("Exported: {}", path.display())
            }
            Self::Markdown(path) => {
                transcript(conn, id()?, &path)?;
                format!("Exported: {}", path.display())
            }
            Self::Import(path, append) => {
                let raw = std::fs::read(&path).map_err(|e| format!("Could not read file: {e}"))?;
                let data: serde_json::Value =
                    serde_json::from_slice(&raw).map_err(|e| format!("Invalid JSON file: {e}"))?;
                drop(raw);
                if append != (data["format"] == transfer::TAIL_FORMAT) {
                    return Err(if append {
                        "Select a recent-messages file."
                    } else {
                        "Select a target session and use Append to end."
                    }
                    .into());
                }
                if append {
                    id()?;
                }
                *last_backup = auto_backup(conn, db_path)?;
                let now = chrono::Utc::now().timestamp_millis();
                let result = if append {
                    transfer::append_tail_json(conn, id()?, &data, now)
                } else {
                    transfer::import_session_json(conn, &data, now)
                }
                .map_err(|e| format!("Could not import: {e}"))?;
                open = Some(result.session_id);
                if append {
                    count = Some(result.message_count);
                    format!(
                        "Appended {} messages to {}",
                        result.message_count, result.title
                    )
                } else {
                    format!(
                        "Imported: {} ({} messages)",
                        result.title, result.message_count
                    )
                }
            }
            Self::Cut(path, _) => {
                let id = id()?;
                if tail.is_empty() {
                    return Err("Select a chat message.".into());
                }
                *last_backup = auto_backup(conn, db_path)?;
                transfer::cut_tail_json(conn, id, tail, &path, version)
                    .map_err(|e| format!("Messages were not deleted: {e}"))?;
                let n = tail
                    .iter()
                    .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
                    .count();
                count = Some(n);
                open = Some(id.into());
                format!("Exported and deleted {n} messages: {}", path.display())
            }
            Self::Delete(ids) => {
                if ids.is_empty() {
                    return Err("Select a session first.".into());
                }
                *last_backup = auto_backup(conn, db_path)?;
                let n = db::delete_sessions(conn, &ids)
                    .map_err(|e| format!("Could not delete session: {}", friendly_error(&e)))?;
                reload = true;
                format!("Deleted {n} session{}.", if n == 1 { "" } else { "s" })
            }
            Self::DeleteMessage(message_id) => {
                let id = id()?;
                *last_backup = auto_backup(conn, db_path)?;
                db::delete_message(
                    conn,
                    id,
                    &message_id,
                    chrono::Utc::now().timestamp_millis(),
                )
                .map_err(|e| format!("Could not delete message: {}", friendly_error(&e)))?;
                open = Some(id.into());
                "Deleted message.".into()
            }
        };
        Ok(Outcome {
            status,
            open,
            count,
            reload,
        })
    }
}
