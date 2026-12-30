//! Committed-change notifications for the local SQLite database.
use crate::db::{friendly_error, list_sessions, load_messages};
use crate::model::{MessageItem, SessionSummary};
use eframe::egui;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

const INTERVAL: Duration = Duration::from_millis(500);

pub struct Snapshot {
    pub sessions: Vec<SessionSummary>,
    pub messages: Vec<MessageItem>,
}

pub enum Event {
    Changed,
    Data(Snapshot),
    Retry(String),
}

pub enum Command {
    Read(Option<String>),
    Applied(bool),
}

pub struct LiveSync {
    pub events: Receiver<Event>,
    pub commands: Sender<Command>,
}

impl LiveSync {
    pub fn start(path: PathBuf, ctx: egui::Context) -> Self {
        let (send, events) = mpsc::channel();
        let (commands, receive) = mpsc::channel();
        std::thread::spawn(move || {
            watch(&path, receive, |event| {
                if send.send(event).is_err() {
                    return false;
                }
                ctx.request_repaint();
                true
            })
        });
        Self { events, commands }
    }
}

fn read_snapshot(conn: &mut Connection, id: Option<&str>) -> rusqlite::Result<Snapshot> {
    let tx = conn.transaction()?;
    let sessions = list_sessions(&tx)?;
    let messages = match id {
        Some(id) if sessions.iter().any(|s| s.id == id) => load_messages(&tx, id)?,
        _ => Vec::new(),
    };
    tx.commit()?;
    Ok(Snapshot { sessions, messages })
}

fn open_reader(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(100))?;
    Ok(conn)
}

fn watch(path: &Path, commands: Receiver<Command>, notify: impl Fn(Event) -> bool) {
    let mut reader = None;
    let mut seen = None;
    let mut last_error = None;
    loop {
        let result = (|| -> rusqlite::Result<bool> {
            if reader.is_none() {
                reader = Some(open_reader(path)?);
            }
            let conn = reader.as_mut().unwrap();
            let version: i64 = conn.query_row("PRAGMA data_version", [], |row| row.get(0))?;
            if seen == Some(version) {
                return Ok(true);
            }
            // Only one outstanding read. No transaction is held while waiting for the UI.
            if !notify(Event::Changed) {
                return Ok(false);
            }
            let Ok(Command::Read(id)) = commands.recv() else {
                return Ok(false);
            };
            let snapshot = read_snapshot(conn, id.as_deref())?;
            if !notify(Event::Data(snapshot)) {
                return Ok(false);
            }
            let Ok(Command::Applied(applied)) = commands.recv() else {
                return Ok(false);
            };
            // Keep the pre-read version so a commit during the read triggers another pass.
            seen = applied.then_some(version);
            Ok(true)
        })();
        match result {
            Ok(false) => return,
            Ok(true) => last_error = None,
            Err(error) => {
                reader = None;
                seen = None;
                let message = friendly_error(&error);
                if last_error.as_ref() != Some(&message) && !notify(Event::Retry(message.clone())) {
                    return;
                }
                last_error = Some(message);
            }
        }
        // Dropping LiveSync disconnects this channel and wakes the worker immediately.
        if !matches!(
            commands.recv_timeout(INTERVAL),
            Err(RecvTimeoutError::Timeout)
        ) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_worker_skips_reloads_and_stops_when_owner_disconnects() {
        let f = crate::test_support::full_fixture();
        let path = f.path.clone();
        let (requests, commands) = mpsc::channel();
        let (send, events) = mpsc::channel();
        let handle = std::thread::spawn(move || watch(&path, commands, |e| send.send(e).is_ok()));
        let deadline = Duration::from_secs(3);
        assert!(matches!(events.recv_timeout(deadline), Ok(Event::Changed)));
        requests.send(Command::Read(None)).unwrap();
        assert!(matches!(events.recv_timeout(deadline), Ok(Event::Data(_))));
        requests.send(Command::Applied(true)).unwrap();
        assert!(matches!(
            events.recv_timeout(INTERVAL * 2),
            Err(RecvTimeoutError::Timeout)
        ));
        drop(requests);
        assert!(matches!(
            events.recv_timeout(deadline),
            Err(RecvTimeoutError::Disconnected)
        ));
        handle.join().unwrap();
    }
}
