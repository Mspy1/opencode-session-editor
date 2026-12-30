use crate::db::friendly_error;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportResult {
    pub session_id: String,
    pub title: String,
    pub message_count: usize,
}

pub fn export_session_json(conn: &Connection, session_id: &str) -> Result<Value, String> {
    let info = conn
        .query_row(
            "SELECT project_id, directory, title, model, agent, cost, tokens_input, tokens_output, \
             tokens_reasoning, tokens_cache_read, tokens_cache_write, time_created, time_updated, \
             time_busy, time_idle, time_viewed, time_archived, idle_outcome \
             FROM session_v2 WHERE id = ?1",
            params![session_id],
            |row| {
                let project_id: String = row.get(0)?;
                let directory: String = row.get(1)?;
                let title: Option<String> = row.get(2)?;
                let model: Option<String> = row.get(3)?;
                let agent: Option<String> = row.get(4)?;
                let cost: f64 = row.get(5)?;
                let tokens_input: i64 = row.get(6)?;
                let tokens_output: i64 = row.get(7)?;
                let tokens_reasoning: i64 = row.get(8)?;
                let tokens_cache_read: i64 = row.get(9)?;
                let tokens_cache_write: i64 = row.get(10)?;
                let time_created: i64 = row.get(11)?;
                let time_updated: i64 = row.get(12)?;
                let time_busy: Option<i64> = row.get(13)?;
                let time_idle: Option<i64> = row.get(14)?;
                let time_viewed: Option<i64> = row.get(15)?;
                let time_archived: Option<i64> = row.get(16)?;
                let idle_outcome: Option<String> = row.get(17)?;

                let mut info = Map::new();
                info.insert("id".to_string(), Value::String(session_id.to_string()));
                info.insert("projectID".to_string(), Value::String(project_id));
                if let Some(model) = model
                    .as_deref()
                    .and_then(|m| serde_json::from_str::<Value>(m).ok())
                {
                    info.insert("model".to_string(), model);
                }
                if let Some(agent) = agent {
                    info.insert("agent".to_string(), Value::String(agent));
                }
                info.insert("cost".to_string(), json!(cost));
                info.insert(
                    "tokens".to_string(),
                    json!({
                        "input": tokens_input,
                        "output": tokens_output,
                        "reasoning": tokens_reasoning,
                        "cache": {"read": tokens_cache_read, "write": tokens_cache_write}
                    }),
                );
                if let Some(outcome) = idle_outcome {
                    info.insert("outcome".to_string(), Value::String(outcome));
                }
                let mut time = Map::new();
                time.insert("created".to_string(), json!(time_created));
                time.insert("updated".to_string(), json!(time_updated));
                if let Some(value) = time_busy {
                    time.insert("busy".to_string(), json!(value));
                }
                if let Some(value) = time_idle {
                    time.insert("idle".to_string(), json!(value));
                }
                if let Some(value) = time_viewed {
                    time.insert("viewed".to_string(), json!(value));
                }
                if let Some(value) = time_archived {
                    time.insert("archived".to_string(), json!(value));
                }
                info.insert("time".to_string(), Value::Object(time));
                if let Some(title) = title
                    && !title.is_empty()
                {
                    info.insert("title".to_string(), Value::String(title));
                }
                info.insert("location".to_string(), json!({"directory": directory}));
                Ok(Value::Object(info))
            },
        )
        .optional()
        .map_err(|e| friendly_error(&e))?
        .ok_or_else(|| "Session not found.".to_string())?;

    let messages = export_messages(conn, session_id, None)?;
    Ok(Value::Object(Map::from_iter([
        ("info".into(), info),
        ("messages".into(), Value::Array(messages)),
    ])))
}

pub const TAIL_FORMAT: &str = "opencode-tail-v1";

pub fn export_tail_json(
    conn: &Connection,
    session_id: &str,
    count: usize,
) -> Result<Value, String> {
    if count == 0 {
        return Err("Select at least one message.".into());
    }
    let messages = export_messages(conn, session_id, Some(count))?;
    if messages.is_empty() {
        return Err("There are no chat messages to export.".into());
    }
    Ok(Value::Object(Map::from_iter([
        ("format".into(), Value::from(TAIL_FORMAT)),
        ("messages".into(), Value::Array(messages)),
    ])))
}

fn export_messages(
    conn: &Connection,
    session_id: &str,
    count: Option<usize>,
) -> Result<Vec<Value>, String> {
    let sql = if count.is_some() {
        "SELECT id,type,data FROM session_message WHERE session_id=?1 AND type IN ('user','assistant')
         ORDER BY seq DESC,time_created DESC,id DESC LIMIT ?2"
    } else {
        "SELECT id,type,data FROM session_message WHERE session_id=?1 ORDER BY seq,time_created,id LIMIT ?2"
    };
    let mut stmt = conn.prepare(sql).map_err(|e| friendly_error(&e))?;
    let rows = stmt
        .query_map(
            params![
                session_id,
                count.map_or(-1, |n| n.min(i64::MAX as usize) as i64)
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .map_err(|e| friendly_error(&e))?;

    let mut messages = Vec::new();
    for row in rows {
        let (id, mtype, raw) = row.map_err(|e| friendly_error(&e))?;
        let mut data = serde_json::from_str::<Value>(&raw)
            .map_err(|_| "Invalid message JSON. Export stopped.")?;
        let obj = data
            .as_object_mut()
            .ok_or("Invalid message record. Export stopped.")?;
        if mtype == "assistant" {
            let parts = load_part_values(conn, session_id, &id)?;
            obj.insert("content".to_string(), Value::Array(parts));
        }
        if count.is_some() {
            for key in ["id", "sessionID", "messageID", "parentID"] {
                obj.remove(key);
            }
        } else {
            obj.insert("id".to_string(), Value::String(id));
        }
        obj.insert("type".to_string(), Value::String(mtype));
        messages.push(data);
    }

    if count.is_some() {
        messages.reverse();
    }
    Ok(messages)
}

fn load_part_values(
    conn: &Connection,
    session_id: &str,
    message_id: &str,
) -> Result<Vec<Value>, String> {
    let mut stmt = conn
        .prepare_cached("SELECT data FROM session_part WHERE message_id = ?1 AND session_id=?2 ORDER BY ordinal ASC")
        .map_err(|e| friendly_error(&e))?;
    let rows = stmt
        .query_map(params![message_id, session_id], |row| {
            row.get::<_, String>(0)
        })
        .map_err(|e| friendly_error(&e))?;
    let mut parts = Vec::new();
    for row in rows {
        let raw = row.map_err(|e| friendly_error(&e))?;
        let part = serde_json::from_str::<Value>(&raw)
            .map_err(|_| "Invalid part JSON. Export stopped.")?;
        if !part.is_object() {
            return Err("Invalid message part. Export stopped.".into());
        }
        parts.push(part);
    }
    Ok(parts)
}

pub fn import_session_json(
    conn: &Connection,
    payload: &Value,
    now_ms: i64,
) -> Result<ImportResult, String> {
    let data = if payload.get("info").is_some() {
        payload
    } else if let Some(inner) = payload.get("data") {
        if inner.get("info").is_some() {
            inner
        } else {
            return Err("Invalid session file: info not found.".to_string());
        }
    } else {
        return Err("Invalid session file: info not found.".to_string());
    };

    let info = data
        .get("info")
        .and_then(Value::as_object)
        .ok_or_else(|| "Invalid session file: info object is missing.".to_string())?;
    let messages = data
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "Invalid session file: messages array is missing.".to_string())?;
    for message in messages {
        let Some(obj) = message.as_object() else {
            return Err("Invalid session file: message record is not an object.".to_string());
        };
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("Invalid session file: message type is missing.")?;
        if matches!(kind, "user" | "assistant") && !valid_chat(message) {
            return Err("Invalid session file: malformed chat message or content.".into());
        }
    }

    let raw_directory = info
        .get("location")
        .and_then(|location| location.get("directory"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let directory = if raw_directory.is_empty() {
        std::env::current_dir()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default()
    } else {
        raw_directory.replace('\\', "/")
    };
    let title = info
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or("Imported session")
        .to_string();

    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(|e| friendly_error(&e))?;

    let mut project_id = info
        .get("projectID")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let project_exists = if project_id.is_empty() {
        false
    } else {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM project WHERE id = ?1)",
            params![project_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|e| friendly_error(&e))?
            != 0
    };
    if !project_exists {
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM project WHERE worktree = ?1 LIMIT 1",
                params![directory],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| friendly_error(&e))?;
        if let Some(id) = existing {
            project_id = id;
        } else {
            project_id = random_hex(40);
            tx.execute(
                "INSERT INTO project (id, worktree, vcs, name, icon_url, icon_url_override, \
                 icon_color, time_created, time_updated, time_initialized, time_active, \
                 time_archived, sandboxes, commands) \
                 VALUES (?1, ?2, NULL, NULL, NULL, NULL, NULL, ?3, ?4, NULL, 0, NULL, '[]', NULL)",
                params![project_id, directory, now_ms, now_ms],
            )
            .map_err(|e| friendly_error(&e))?;
        }
    }

    let session_id = generate_id(&tx, "session_v2", "ses_")?;
    let version: String = tx
        .query_row(
            "SELECT version FROM session_v2 ORDER BY time_updated DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| friendly_error(&e))?
        .unwrap_or_else(|| "2.6.7".to_string());
    let slug = format!("imported-{}", &session_id[4..10.min(session_id.len())]);
    let model = info
        .get("model")
        .filter(|value| !value.is_null())
        .map(Value::to_string);
    let cost = info.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
    let tokens_input = map_i64(info, &["tokens", "input"]).unwrap_or(0);
    let tokens_output = map_i64(info, &["tokens", "output"]).unwrap_or(0);
    let tokens_reasoning = map_i64(info, &["tokens", "reasoning"]).unwrap_or(0);
    let tokens_cache_read = map_i64(info, &["tokens", "cache", "read"]).unwrap_or(0);
    let tokens_cache_write = map_i64(info, &["tokens", "cache", "write"]).unwrap_or(0);
    let created_ms = map_i64(info, &["time", "created"]).unwrap_or(now_ms);
    let time_busy = map_i64(info, &["time", "busy"]);
    let time_idle = map_i64(info, &["time", "idle"]);
    let agent = info.get("agent").and_then(Value::as_str);
    let outcome = info.get("outcome").and_then(Value::as_str);

    tx.execute(
        "INSERT INTO session_v2 (id, project_id, workspace_id, parent_id, fork_session_id, \
         fork_boundary, slug, directory, path, title, version, share_url, summary_additions, \
         summary_deletions, summary_files, summary_diffs, metadata, cost, tokens_input, \
         tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, revert, \
         permission, agent, model, time_created, time_updated, time_busy, time_idle, time_viewed, \
         idle_outcome, time_compacting, time_archived, time_suspended, resume_attempts, doorbell) \
         VALUES (?1, ?2, NULL, NULL, NULL, NULL, ?3, ?4, '', ?5, ?6, NULL, NULL, NULL, NULL, \
         NULL, NULL, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL, ?13, ?14, ?15, ?16, ?17, ?18, NULL, \
         ?19, NULL, NULL, NULL, 0, 0)",
        params![
            session_id,
            project_id,
            slug,
            directory,
            title,
            version,
            cost,
            tokens_input,
            tokens_output,
            tokens_reasoning,
            tokens_cache_read,
            tokens_cache_write,
            agent,
            model,
            created_ms,
            now_ms,
            time_busy,
            time_idle,
            outcome,
        ],
    )
    .map_err(|e| friendly_error(&e))?;

    insert_messages(&tx, &session_id, messages, 0, now_ms)?;
    tx.commit().map_err(|e| friendly_error(&e))?;
    Ok(ImportResult {
        session_id,
        title,
        message_count: messages.len(),
    })
}

fn valid_chat(msg: &Value) -> bool {
    match msg["type"].as_str() {
        Some("user") => msg["text"].is_string(),
        Some("assistant") => msg["content"].as_array().is_some_and(|parts| {
            parts.iter().all(|p| {
                p["type"].as_str().is_some_and(|kind| {
                    !kind.trim().is_empty()
                        && (!matches!(kind, "reasoning" | "text") || p["text"].is_string())
                })
            })
        }),
        _ => false,
    }
}

fn validated_tail(payload: &Value) -> Result<&[Value], String> {
    if payload["format"] != TAIL_FORMAT {
        return Err("Select a recent-messages file.".into());
    }
    let messages = payload["messages"]
        .as_array()
        .filter(|m| !m.is_empty())
        .ok_or("Message list is empty or invalid.")?;
    for msg in messages {
        let valid = valid_chat(msg);
        if !valid {
            return Err("Invalid chat message or message part.".into());
        }
    }
    Ok(messages)
}

pub fn cut_tail_json(
    conn: &Connection,
    session_id: &str,
    selected: &[crate::model::MessageItem],
    path: &std::path::Path,
    loaded_version: Option<i64>,
) -> Result<(), String> {
    use std::io::{Read, Seek, Write};
    let changed = "The session changed. Refresh and select the message again.";
    let first = selected.first().ok_or(changed)?;
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(|e| friendly_error(&e))?;
    let version: i64 = tx
        .query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(|e| friendly_error(&e))?;
    if Some(version) != loaded_version {
        return Err("The database changed. Refresh and select the message again.".into());
    }
    let current = crate::db::load_messages(&tx, session_id).map_err(|e| friendly_error(&e))?;
    if !current.ends_with(selected) {
        return Err(changed.into());
    }
    // Use the card's actual boundary, including rows the display skipped as malformed.
    let ids: Vec<_> = selected
        .iter()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
        .map(|m| m.id.as_str())
        .collect();
    let mut stmt = tx.prepare(
        "SELECT id, (SELECT COUNT(*) FROM session_part WHERE message_id=m.id),
         EXISTS(SELECT 1 FROM session_part p WHERE p.message_id=m.id AND
           (p.session_id<>m.session_id OR CASE WHEN json_valid(p.data)
             THEN json_extract(p.data,'$.type') IS NOT p.type ELSE 1 END))
         FROM session_message m WHERE session_id=?1 AND type IN ('user','assistant')
         AND (seq,time_created,id) >= (SELECT seq,time_created,id FROM session_message WHERE session_id=?1 AND id=?2)
         ORDER BY seq,time_created,id"
    ).map_err(|e|friendly_error(&e))?;
    let rows = stmt
        .query_map(params![session_id, first.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })
        .map_err(|e| friendly_error(&e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| friendly_error(&e))?;
    drop(stmt);
    if !rows.iter().map(|r| r.0.as_str()).eq(ids.iter().copied()) {
        return Err(changed.into());
    }
    let payload = export_tail_json(&tx, session_id, ids.len())?;
    let messages = validated_tail(&payload)?;
    if messages.len() != ids.len()
        || messages.iter().zip(&rows).any(|(m, (_, n, invalid))| {
            let parts = if m["type"] == "assistant" {
                m["content"].as_array().map_or(0, Vec::len)
            } else {
                0
            };
            *invalid || parts as i64 != *n
        })
    {
        return Err("Missing or corrupt message content. Deletion was cancelled.".into());
    }
    // Never truncate an existing file (including the database or an earlier export).
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("Choose a new file name: {e}"))?;
    let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
    let mut check = Vec::new();
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .and_then(|_| file.rewind())
        .and_then(|_| file.read_to_end(&mut check))
        .map_err(|e| format!("Could not verify the file: {e}"))?;
    if check != bytes {
        return Err("Could not verify the file.".into());
    }
    for id in ids {
        tx.execute(
            "DELETE FROM session_part WHERE session_id=?1 AND message_id=?2",
            params![session_id, id],
        )
        .map_err(|e| friendly_error(&e))?;
        if tx
            .execute(
                "DELETE FROM session_message WHERE session_id=?1 AND id=?2",
                params![session_id, id],
            )
            .map_err(|e| friendly_error(&e))?
            != 1
        {
            return Err(changed.into());
        }
    }
    tx.execute(
        "UPDATE session_v2 SET time_updated=MAX(time_updated,?1) WHERE id=?2",
        params![chrono::Utc::now().timestamp_millis(), session_id],
    )
    .map_err(|e| friendly_error(&e))?;
    tx.commit().map_err(|e| friendly_error(&e))
}

pub fn append_tail_json(
    conn: &Connection,
    session_id: &str,
    payload: &Value,
    now_ms: i64,
) -> Result<ImportResult, String> {
    let messages = validated_tail(payload)?;
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(|e| friendly_error(&e))?;
    let title: String = tx
        .query_row(
            "SELECT COALESCE(title,'') FROM session_v2 WHERE id=?1",
            [session_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| friendly_error(&e))?
        .ok_or("Target session not found.")?;
    let last: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(seq),0) FROM session_message WHERE session_id=?1",
            [session_id],
            |r| r.get(0),
        )
        .map_err(|e| friendly_error(&e))?;
    insert_messages(&tx, session_id, messages, last, now_ms)?;
    tx.execute(
        "UPDATE session_v2 SET time_updated=MAX(time_updated,?1) WHERE id=?2",
        params![now_ms, session_id],
    )
    .map_err(|e| friendly_error(&e))?;
    tx.commit().map_err(|e| friendly_error(&e))?;
    Ok(ImportResult {
        session_id: session_id.into(),
        title,
        message_count: messages.len(),
    })
}

fn insert_messages(
    tx: &Transaction<'_>,
    session_id: &str,
    messages: &[Value],
    mut seq: i64,
    now_ms: i64,
) -> Result<(), String> {
    for message in messages {
        seq = seq
            .checked_add(1)
            .ok_or("Message sequence limit exceeded.")?;
        let obj = message
            .as_object()
            .ok_or_else(|| "Invalid session file: message record is not an object.".to_string())?;
        let mtype = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "Invalid session file: message type is missing.".to_string())?
            .to_string();
        let mut data_map = obj.clone();
        data_map.remove("id");
        data_map.remove("type");
        let content = if mtype == "assistant" {
            data_map.remove("content")
        } else {
            None
        };
        if mtype == "assistant" {
            data_map.insert("content".to_string(), Value::Array(Vec::new()));
        }
        let message_created = map_i64(&data_map, &["time", "created"]).unwrap_or(now_ms);
        let message_id = generate_id(tx, "session_message", "msg_")?;
        let data_str = Value::Object(data_map).to_string();
        tx.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, \
             data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                message_id,
                session_id,
                mtype,
                seq,
                message_created,
                message_created,
                data_str
            ],
        )
        .map_err(|e| friendly_error(&e))?;

        if mtype == "assistant"
            && let Some(parts) = content.as_ref().and_then(Value::as_array)
        {
            for (ordinal, part) in parts.iter().enumerate() {
                let Some(part_obj) = part.as_object() else {
                    continue;
                };
                let part_type = part_obj
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("text");
                let call_id = part_obj
                    .get("callID")
                    .or_else(|| part_obj.get("call_id"))
                    .or_else(|| part_obj.get("id"))
                    .and_then(Value::as_str);
                let part_created = part
                    .pointer("/time/created")
                    .and_then(Value::as_i64)
                    .unwrap_or(message_created);
                let part_updated = part
                    .pointer("/time/completed")
                    .and_then(Value::as_i64)
                    .unwrap_or(part_created);
                tx.execute(
                    "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, \
                         time_created, time_updated, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        message_id,
                        session_id,
                        ordinal as i64,
                        part_type,
                        call_id,
                        part_created,
                        part_updated,
                        part.to_string()
                    ],
                )
                .map_err(|e| friendly_error(&e))?;
            }
        }
    }
    Ok(())
}

fn map_i64(map: &Map<String, Value>, path: &[&str]) -> Option<i64> {
    let mut value: Option<&Value> = None;
    for (index, key) in path.iter().enumerate() {
        value = if index == 0 {
            map.get(*key)
        } else {
            value.and_then(|current| current.get(*key))
        };
    }
    value.and_then(Value::as_i64)
}

fn generate_id(conn: &Connection, table: &str, prefix: &str) -> Result<String, String> {
    let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)");
    for _ in 0..100 {
        let id = format!("{prefix}{}", random_token(26));
        let exists: i64 = conn
            .query_row(&sql, params![id], |row| row.get(0))
            .map_err(|e| friendly_error(&e))?;
        if exists == 0 {
            return Ok(id);
        }
    }
    Err("Could not generate a new record ID.".to_string())
}

fn random_state() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let seed = nanos
        ^ ((std::process::id() as u64).rotate_left(17))
        ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if seed == 0 {
        0xA5A5_5A5A_1234_5678
    } else {
        seed
    }
}

fn next_state(state: &mut u64) -> u64 {
    let mut value = *state;
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    *state = value;
    value
}

fn random_token(len: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut state = random_state();
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let value = next_state(&mut state);
        out.push(ALPHABET[(value % ALPHABET.len() as u64) as usize] as char);
    }
    out
}

fn random_hex(len: usize) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut state = random_state();
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let value = next_state(&mut state);
        out.push(HEX[(value % HEX.len() as u64) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::load_messages;
    use crate::test_support::{add_project, add_session, full_fixture};
    use rusqlite::params;
    use serde_json::json;

    fn seed_session(conn: &Connection) -> &'static str {
        add_project(conn, "p1", "C:/x");
        add_session(conn, "s1", "p1", "Deneme Oturumu", "C:/x", 1000);
        conn.execute(
            "UPDATE session_v2 SET model = ?1, agent = 'build', cost = 0.25, tokens_input = 10, \
             tokens_output = 20, tokens_reasoning = 30, tokens_cache_read = 40, tokens_cache_write = 5, \
             idle_outcome = 'succeeded', time_busy = 1100, time_idle = 1200 WHERE id = 's1'",
            params![r#"{"id":"model-x","providerID":"p"}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES ('u1', 's1', 'user', 1, 1000, 1000, ?1)",
            params![
                r#"{"time":{"created":1000},"text":"Merhaba dünya","files":[],"agents":[]}"#
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES ('a1', 's1', 'assistant', 2, 2000, 2000, ?1)",
            params![
                r#"{"time":{"created":2000,"completed":2500},"agent":"build","model":{"id":"model-x","providerID":"p"},"credentialID":"cred_1","content":[],"finish":"stop","cost":0.25,"tokens":{"input":10,"output":20,"reasoning":30,"cache":{"read":40,"write":5}}}"#
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) \
             VALUES ('a1', 's1', 0, 'reasoning', NULL, 2001, 2001, ?1)",
            params![r#"{"type":"reasoning","text":"düşünce","native":{"r":1}}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) \
             VALUES ('a1', 's1', 1, 'text', NULL, 2002, 2002, ?1)",
            params![r#"{"type":"text","text":"yanıt metni","native":{"t":1}}"#],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) \
             VALUES ('a1', 's1', 2, 'tool', 'call_1', 2003, 2003, ?1)",
            params![
                r#"{"type":"tool","id":"call_1","name":"shell","executed":true,"state":{"status":"completed","input":{},"content":[]},"time":{"created":2003}}"#
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
             VALUES ('i1', 's1', 'idle', 3, 2600, 2600, ?1)",
            params![r#"{"time":{"created":2600},"outcome":"succeeded"}"#],
        )
        .unwrap();
        "s1"
    }

    #[test]
    fn damaged_data_cannot_silently_disappear_from_an_export() {
        let f = full_fixture();
        seed_session(&f.conn);
        f.conn
            .execute_batch("UPDATE session_part SET data='broken' WHERE ordinal=1")
            .unwrap();
        assert!(export_session_json(&f.conn, "s1").is_err());
        assert!(export_tail_json(&f.conn, "s1", 2).is_err());
        f.conn
            .execute_batch(
                "DELETE FROM session_part;UPDATE session_message SET data='[]' WHERE type='user'",
            )
            .unwrap();
        assert!(export_session_json(&f.conn, "s1").is_err());
    }

    #[test]
    fn export_does_not_mix_parts_from_another_session() {
        let f = full_fixture();
        seed_session(&f.conn);
        add_session(&f.conn, "s2", "p1", "Other", "C:/x", 1);
        f.conn
            .execute(
                "UPDATE session_part SET session_id='s2' WHERE ordinal=0",
                [],
            )
            .unwrap();
        let data = export_session_json(&f.conn, "s1").unwrap();
        assert!(!data.to_string().contains("düşünce"));
    }

    #[test]
    fn tail_counts_chat_only_and_rolls_back_invalid_input() {
        let f = full_fixture();
        seed_session(&f.conn);
        let c = &f.conn;
        assert!(export_tail_json(c, "s1", 0).is_err());
        let mut p = export_tail_json(c, "s1", 500).unwrap();
        assert_eq!(p["messages"].as_array().unwrap().len(), 2);
        assert_eq!(p["messages"][0]["type"], "user");
        assert_eq!(p["messages"][1]["content"][2]["id"], "call_1");
        add_session(c, "s2", "p1", "Hedef", "C:/x", 1000);
        append_tail_json(c, "s2", &p, 3000).unwrap();
        let msgs = load_messages(c, "s2").unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].parts[0].text, "Merhaba dünya");
        assert_eq!(msgs[1].parts.len(), 3);
        p["messages"][1]["content"][1] = Value::Null;
        assert!(append_tail_json(c, "s2", &p, 4000).is_err());
        assert_eq!(load_messages(c, "s2").unwrap(), msgs);
    }

    #[test]
    fn export_builds_opencode_transfer_shape() {
        let f = full_fixture();
        seed_session(&f.conn);

        let exported = export_session_json(&f.conn, "s1").unwrap();

        assert_eq!(exported["info"]["id"], "s1");
        assert_eq!(exported["info"]["projectID"], "p1");
        assert_eq!(exported["info"]["title"], "Deneme Oturumu");
        assert_eq!(exported["info"]["location"]["directory"], "C:/x");
        assert_eq!(exported["info"]["model"]["id"], "model-x");
        assert_eq!(exported["info"]["cost"], 0.25);
        assert_eq!(exported["info"]["tokens"]["input"], 10);
        assert_eq!(exported["info"]["tokens"]["reasoning"], 30);
        assert_eq!(exported["info"]["tokens"]["cache"]["read"], 40);
        assert_eq!(exported["info"]["outcome"], "succeeded");
        assert_eq!(exported["info"]["time"]["created"], 0);

        let messages = exported["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0]["id"], "u1");
        assert_eq!(messages[0]["type"], "user");
        assert_eq!(messages[0]["text"], "Merhaba dünya");
        assert_eq!(messages[1]["type"], "assistant");
        let content = messages[1]["content"].as_array().unwrap();
        assert_eq!(content.len(), 3);
        assert_eq!(content[0]["type"], "reasoning");
        assert_eq!(content[0]["text"], "düşünce");
        assert_eq!(content[1]["type"], "text");
        assert_eq!(content[1]["text"], "yanıt metni");
        assert_eq!(content[2]["type"], "tool");
        assert_eq!(content[2]["name"], "shell");
        assert_eq!(messages[2]["type"], "idle");
        assert_eq!(messages[2]["outcome"], "succeeded");
    }

    #[test]
    fn import_creates_new_session_with_new_ids_and_roundtrips() {
        let f = full_fixture();
        seed_session(&f.conn);
        let exported = export_session_json(&f.conn, "s1").unwrap();

        let result = import_session_json(&f.conn, &exported, 99999).unwrap();

        assert_ne!(result.session_id, "s1");
        assert!(result.session_id.starts_with("ses_"));
        assert_eq!(result.title, "Deneme Oturumu");
        assert_eq!(result.message_count, 3);
        let sessions: i64 = f
            .conn
            .query_row("SELECT COUNT(*) FROM session_v2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sessions, 2);
        let updated: i64 = f
            .conn
            .query_row(
                "SELECT time_updated FROM session_v2 WHERE id = ?1",
                params![result.session_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(updated, 99999);
        let project_id: String = f
            .conn
            .query_row(
                "SELECT project_id FROM session_v2 WHERE id = ?1",
                params![result.session_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(project_id, "p1");

        let messages = load_messages(&f.conn, &result.session_id).unwrap();
        assert_eq!(messages.len(), 3);
        assert_ne!(messages[0].id, "u1");
        assert_ne!(messages[1].id, "a1");
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].parts[0].text, "Merhaba dünya");
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].parts.len(), 3);
        assert_eq!(messages[1].parts[0].kind, "reasoning");
        assert_eq!(messages[1].parts[0].text, "düşünce");
        assert!(messages[1].parts[0].editable);
        assert_eq!(messages[1].parts[1].kind, "text");
        assert_eq!(messages[1].parts[1].text, "yanıt metni");
        assert_eq!(messages[1].parts[2].kind, "tool");
        assert!(!messages[1].parts[2].editable);
        assert_eq!(messages[2].role, "idle");
        assert_eq!(messages[2].parts[0].text, "status: succeeded");

        let original = load_messages(&f.conn, "s1").unwrap();
        assert_eq!(original[0].parts[0].text, "Merhaba dünya");
        let raw_call_id: Option<String> = f
            .conn
            .query_row(
                "SELECT call_id FROM session_part WHERE session_id = ?1 AND type = 'tool'",
                params![result.session_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw_call_id.as_deref(), Some("call_1"));
    }

    #[test]
    fn imported_edits_from_json_are_applied() {
        let f = full_fixture();
        seed_session(&f.conn);
        let mut exported = export_session_json(&f.conn, "s1").unwrap();
        exported["messages"][0]["text"] = json!("düzenlenmiş import metni");
        exported["messages"][1]["content"][0]["text"] = json!("yeni düşünce");
        exported["messages"][1]["content"][1]["text"] = json!("yeni yanıt");

        let result = import_session_json(&f.conn, &exported, 99999).unwrap();

        let messages = load_messages(&f.conn, &result.session_id).unwrap();
        assert_eq!(messages[0].parts[0].text, "düzenlenmiş import metni");
        assert_eq!(messages[1].parts[0].text, "yeni düşünce");
        assert_eq!(messages[1].parts[1].text, "yeni yanıt");
        let original = load_messages(&f.conn, "s1").unwrap();
        assert_eq!(original[0].parts[0].text, "Merhaba dünya");
        assert_eq!(original[1].parts[0].text, "düşünce");
    }

    #[test]
    fn import_accepts_api_export_envelope() {
        let f = full_fixture();
        seed_session(&f.conn);
        let exported = export_session_json(&f.conn, "s1").unwrap();
        let envelope = json!({"data": exported});

        let result = import_session_json(&f.conn, &envelope, 12345).unwrap();

        assert_eq!(result.message_count, 3);
        let messages = load_messages(&f.conn, &result.session_id).unwrap();
        assert_eq!(messages[0].parts[0].text, "Merhaba dünya");
    }

    #[test]
    fn import_creates_missing_project_and_reuses_it() {
        let f = full_fixture();
        let payload = json!({
            "info": {
                "id": "ses_old",
                "projectID": "p-unknown",
                "title": "Yeni Proje",
                "cost": 0,
                "tokens": {"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 0}},
                "time": {"created": 100, "updated": 200},
                "location": {"directory": "C:\\New\\Dir"}
            },
            "messages": [
                {"id": "msg_a", "time": {"created": 100}, "type": "user", "text": "selam", "files": []}
            ]
        });

        let first = import_session_json(&f.conn, &payload, 5000).unwrap();
        let project_id: String = f
            .conn
            .query_row(
                "SELECT project_id FROM session_v2 WHERE id = ?1",
                params![first.session_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(project_id, "p-unknown");
        let (worktree, sandboxes): (String, String) = f
            .conn
            .query_row(
                "SELECT worktree, sandboxes FROM project WHERE id = ?1",
                params![project_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(worktree, "C:/New/Dir");
        assert_eq!(sandboxes, "[]");
        assert_eq!(first.title, "Yeni Proje");

        let second = import_session_json(&f.conn, &payload, 6000).unwrap();
        assert_ne!(second.session_id, first.session_id);
        let project_count: i64 = f
            .conn
            .query_row("SELECT COUNT(*) FROM project", [], |r| r.get(0))
            .unwrap();
        assert_eq!(project_count, 1);
    }

    #[test]
    fn import_uses_existing_project_id_when_present() {
        let f = full_fixture();
        add_project(&f.conn, "p1", "C:/existing");
        let payload = json!({
            "info": {
                "id": "ses_old",
                "projectID": "p1",
                "title": "Mevcut Proje",
                "location": {"directory": "C:/other"}
            },
            "messages": []
        });

        let result = import_session_json(&f.conn, &payload, 1000).unwrap();

        let project_id: String = f
            .conn
            .query_row(
                "SELECT project_id FROM session_v2 WHERE id = ?1",
                params![result.session_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(project_id, "p1");
        assert_eq!(result.message_count, 0);
    }

    #[test]
    fn import_rejects_invalid_payload_without_partial_rows() {
        let f = full_fixture();
        seed_session(&f.conn);
        let bad_inputs = [
            json!({"info":{},"messages":[{"type":"assistant","content":[null]}]}),
            json!({"info":{},"messages":[{"type":"assistant","content":"bad"}]}),
            json!({"info":{},"messages":[{"type":"assistant","content":[{"type":"text","text":123}]}]}),
            json!({"info":{},"messages":[{"type":"user","text":null}]}),
            json!(null),
            json!({}),
            json!({"info": {}, "messages": "dizi değil"}),
            json!({"info": {}, "messages": [123]}),
            json!({"info": "nesne değil", "messages": []}),
        ];
        for payload in bad_inputs {
            assert!(import_session_json(&f.conn, &payload, 1).is_err());
            let sessions: i64 = f
                .conn
                .query_row("SELECT COUNT(*) FROM session_v2", [], |r| r.get(0))
                .unwrap();
            assert_eq!(sessions, 1);
        }
    }

    #[test]
    fn export_and_import_include_editable_compaction_summary() {
        let f = full_fixture();
        seed_session(&f.conn);
        f.conn
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) \
                 VALUES ('c1', 's1', 'compaction', 4, 3000, 3000, ?1)",
                params![r#"{"time":{"created":3000},"summary":"özet metni","status":"completed","reason":"manual"}"#],
            )
            .unwrap();

        let mut exported = export_session_json(&f.conn, "s1").unwrap();
        let compaction = exported["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|message| message["type"] == "compaction")
            .unwrap()
            .clone();
        assert_eq!(compaction["summary"], "özet metni");
        assert_eq!(compaction["status"], "completed");

        let msg_index = exported["messages"]
            .as_array()
            .unwrap()
            .iter()
            .position(|message| message["type"] == "compaction")
            .unwrap();
        exported["messages"][msg_index]["summary"] = json!("dosyadan düzenlenmiş özet");

        let result = import_session_json(&f.conn, &exported, 55555).unwrap();
        let messages = load_messages(&f.conn, &result.session_id).unwrap();
        let imported_compaction = messages
            .iter()
            .find(|message| message.role == "compaction")
            .unwrap();
        assert_eq!(
            imported_compaction.parts[0].text,
            "dosyadan düzenlenmiş özet"
        );
        assert!(imported_compaction.parts[0].editable);
        assert_eq!(imported_compaction.parts[0].kind, "summary");
        let original = load_messages(&f.conn, "s1").unwrap();
        let original_compaction = original
            .iter()
            .find(|message| message.role == "compaction")
            .unwrap();
        assert_eq!(original_compaction.parts[0].text, "özet metni");
    }

    #[test]
    fn export_missing_session_returns_err() {
        let f = full_fixture();
        assert!(export_session_json(&f.conn, "ses_yok").is_err());
    }
}
