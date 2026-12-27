use rusqlite::{Connection, params};
use std::path::PathBuf;
use tempfile::{TempDir, tempdir};

pub const FULL_SCHEMA: &str = r#"
CREATE TABLE project (
    id TEXT PRIMARY KEY,
    worktree TEXT NOT NULL,
    vcs TEXT,
    name TEXT,
    icon_url TEXT,
    icon_url_override TEXT,
    icon_color TEXT,
    time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL,
    time_initialized INTEGER,
    time_active INTEGER DEFAULT 0 NOT NULL,
    time_archived INTEGER,
    sandboxes TEXT NOT NULL,
    commands TEXT
);
CREATE TABLE session_v2 (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    workspace_id TEXT,
    parent_id TEXT,
    fork_session_id TEXT,
    fork_boundary TEXT,
    slug TEXT NOT NULL,
    directory TEXT NOT NULL,
    path TEXT,
    title TEXT,
    version TEXT NOT NULL,
    share_url TEXT,
    summary_additions INTEGER,
    summary_deletions INTEGER,
    summary_files INTEGER,
    summary_diffs TEXT,
    metadata TEXT,
    cost REAL DEFAULT 0 NOT NULL,
    tokens_input INTEGER DEFAULT 0 NOT NULL,
    tokens_output INTEGER DEFAULT 0 NOT NULL,
    tokens_reasoning INTEGER DEFAULT 0 NOT NULL,
    tokens_cache_read INTEGER DEFAULT 0 NOT NULL,
    tokens_cache_write INTEGER DEFAULT 0 NOT NULL,
    revert TEXT,
    permission TEXT,
    agent TEXT,
    model TEXT,
    time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL,
    time_busy INTEGER,
    time_idle INTEGER,
    time_viewed INTEGER,
    idle_outcome TEXT,
    time_compacting INTEGER,
    time_archived INTEGER,
    time_suspended INTEGER,
    resume_attempts INTEGER DEFAULT 0 NOT NULL,
    doorbell INTEGER DEFAULT false NOT NULL,
    CONSTRAINT fk_session_v2_project_id_project_id_fk FOREIGN KEY (project_id) REFERENCES project(id) ON DELETE CASCADE
);
CREATE TABLE session_message (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    type TEXT NOT NULL,
    seq INTEGER NOT NULL,
    time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL,
    data TEXT NOT NULL,
    CONSTRAINT fk_session_message_session_id_session_v2_id_fk FOREIGN KEY (session_id) REFERENCES session_v2(id) ON DELETE CASCADE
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
    CONSTRAINT session_part_pk PRIMARY KEY (message_id, ordinal),
    CONSTRAINT fk_session_part_message_id_session_message_id_fk FOREIGN KEY (message_id) REFERENCES session_message(id) ON DELETE CASCADE,
    CONSTRAINT fk_session_part_session_id_session_v2_id_fk FOREIGN KEY (session_id) REFERENCES session_v2(id) ON DELETE CASCADE
);
"#;

pub struct TestDb {
    pub _dir: TempDir,
    pub path: PathBuf,
    pub conn: Connection,
}

pub fn full_fixture() -> TestDb {
    let dir = tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(FULL_SCHEMA).unwrap();
    TestDb {
        _dir: dir,
        path,
        conn,
    }
}

pub fn add_project(conn: &Connection, id: &str, worktree: &str) {
    conn.execute(
        "INSERT INTO project (id, worktree, vcs, name, icon_url, icon_url_override, icon_color, \
         time_created, time_updated, time_initialized, time_active, time_archived, sandboxes, commands) \
         VALUES (?1, ?2, NULL, NULL, NULL, NULL, NULL, 0, 0, NULL, 0, NULL, '[]', NULL)",
        params![id, worktree],
    )
    .unwrap();
}

pub fn add_session(
    conn: &Connection,
    id: &str,
    project_id: &str,
    title: &str,
    directory: &str,
    updated_ms: i64,
) {
    conn.execute(
        "INSERT INTO session_v2 (id, project_id, slug, directory, path, title, version, cost, \
         tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, \
         time_created, time_updated, resume_attempts, doorbell) \
         VALUES (?1, ?2, ?1, ?3, '', ?4, '2.6.7', 0, 0, 0, 0, 0, 0, 0, ?5, 0, 0)",
        params![id, project_id, directory, title, updated_ms],
    )
    .unwrap();
}
