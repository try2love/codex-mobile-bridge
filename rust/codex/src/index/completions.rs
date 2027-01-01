//! Observe appended Codex task boundaries without attaching to a session.
use super::{Codex, Index, session};
use crate::history::{check_thread, checked_path};
use anyhow::{Result, ensure};
use bridge_domain::Source;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
    time::SystemTime,
};
use uuid::Uuid;

const READ_BUDGET: usize = 8;
const WINDOW: u64 = 1024 * 1024;
const MAX_EVENTS: usize = 32;

#[derive(Clone, Default)]
pub struct CompletionScanner {
    threads: HashMap<Uuid, Observed>,
    round: u64,
}

#[derive(Clone, Default)]
struct Observed {
    attempted: u64,
    cursor: Option<Cursor>,
}

#[derive(Clone, Eq, PartialEq)]
struct Origin {
    path: PathBuf,
    source: Source,
    cwd: String,
    provider: String,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: (u64, u64),
}

impl Origin {
    fn new(path: PathBuf, meta: &Metadata, session: bridge_domain::Session) -> Self {
        Self {
            path,
            source: session.source,
            cwd: session.cwd,
            provider: session.model_provider,
            created: meta.created().ok(),
            #[cfg(unix)]
            inode: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino())
            },
        }
    }
}

#[derive(Clone)]
struct Cursor {
    origin: Origin,
    offset: u64,
    modified: SystemTime,
    length: u64,
    boundary: [u8; 32],
    running: Option<String>,
    skip_fragment: bool,
    more: bool,
}

impl CompletionScanner {
    pub async fn poll(&mut self, codex: &Codex) -> Result<Vec<(Uuid, String)>> {
        let mut next = self.clone();
        let (next, events) = codex
            .read(move |index| {
                let events = next.scan(index)?;
                Ok((next, events))
            })
            .await?;
        *self = next;
        Ok(events)
    }

    fn scan(&mut self, index: Index) -> Result<Vec<(Uuid, String)>> {
        let mut statement = index.db.prepare(&format!(
            "SELECT * FROM ({}) WHERE origin IS NOT NULL AND archived=0 ORDER BY updated_at DESC,id DESC LIMIT 100",
            index.projection
        ))?;
        let mut rows = statement.query([])?;
        let mut next = HashMap::new();
        let mut changed = Vec::new();
        let mut cold = Vec::new();
        while let Some(entry) = rows.next()? {
            let (Ok(row), Ok(path)) = (session(entry), entry.get::<_, String>("rollout_path"))
            else {
                continue;
            };
            let thread = row.id;
            if thread.is_nil() || next.contains_key(&thread) {
                continue;
            }
            let Ok(path) = checked_path(&index.root, path.into()) else {
                continue;
            };
            let Ok(meta) = path.metadata() else { continue };
            let origin = Origin::new(path, &meta, row);
            let observed = self.threads.remove(&thread).unwrap_or_default();
            let candidate = (observed.attempted, thread, origin);
            match &observed.cursor {
                Some(cursor)
                    if !cursor.more
                        && cursor.origin == candidate.2
                        && cursor.length == meta.len()
                        && meta.modified().ok() == Some(cursor.modified) => {}
                Some(_) => changed.push(candidate),
                None => cold.push(candidate),
            }
            next.insert(thread, observed);
        }
        self.threads = next;
        self.round = self.round.saturating_add(1);
        // Account for failed reads as well. Have one cold slot even under load.
        changed.sort_by_key(|entry| entry.0);
        cold.sort_by_key(|entry| entry.0);
        let budget = READ_BUDGET - usize::from(!cold.is_empty());
        let mut events = Vec::new();
        for (_, thread, origin) in changed
            .into_iter()
            .take(budget)
            .chain(cold)
            .take(READ_BUDGET)
        {
            let observed = self.threads.get_mut(&thread).unwrap();
            observed.attempted = self.round;
            if let Ok((cursor, completed)) = inspect(thread, origin, observed.cursor.as_ref()) {
                observed.cursor = Some(cursor);
                events.extend(completed.into_iter().map(|turn| (thread, turn)));
            } else {
                // An interrupted chain of evidence needs a fresh, silent baseline.
                observed.cursor = None;
            }
        }
        Ok(events)
    }
}

fn boundary(file: &mut File, offset: u64) -> Result<[u8; 32]> {
    let size = offset.min(4096);
    let mut bytes = vec![0; size as usize];
    file.seek(SeekFrom::Start(offset - size))?;
    file.read_exact(&mut bytes)?;
    Ok(Sha256::digest(bytes).into())
}

fn inspect(
    thread: Uuid,
    origin: Origin,
    previous: Option<&Cursor>,
) -> Result<(Cursor, Vec<String>)> {
    let mut file = File::open(&origin.path)?;
    let meta = file.metadata()?;
    let length = meta.len();
    let modified = meta.modified()?;
    let mut header = Vec::new();
    BufReader::new((&mut file).take(WINDOW)).read_until(b'\n', &mut header)?;
    let meta: Value = serde_json::from_slice(&header)?;
    ensure!(
        meta["type"] == "session_meta" && meta["payload"]["id"] == thread.to_string(),
        "unexpected rollout"
    );
    let header_end = header.len() as u64;
    let mut running = None;
    let mut offset = header_end.max(length.saturating_sub(WINDOW));
    let mut skip_fragment = offset > header_end;
    let mut baseline = true;
    if let Some(old) = previous
        && old.origin == origin
        && old.length <= length
        && old.offset >= header_end
        && boundary(&mut file, old.offset)? == old.boundary
    {
        baseline = false;
        running.clone_from(&old.running);
        offset = old.offset;
        skip_fragment = old.skip_fragment;
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    (&mut file)
        .take((length - offset).min(WINDOW))
        .read_to_end(&mut bytes)?;
    let mut completed = Vec::new();
    let mut more = offset + (bytes.len() as u64) < length;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if !line.ends_with(b"\n") && !baseline {
            // Leave a partial last line for the next poll. A record larger
            // than the entire window cannot be decoded in this reader.
            if line.len() as u64 == WINDOW {
                offset += WINDOW;
                skip_fragment = true;
                running = None;
            }
            break;
        }
        offset += line.len() as u64;
        if std::mem::take(&mut skip_fragment) || line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let record: Value = serde_json::from_slice(line)?;
        if record["type"] != "event_msg" {
            continue;
        }
        let payload = &record["payload"];
        check_thread(payload, thread)?;
        let turn = payload
            .get("turn_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control));
        match payload["type"].as_str() {
            Some("task_started") => running = turn.map(str::to_owned),
            Some("turn_aborted") => running = None,
            Some("task_complete") => {
                let Some(started) = running.take() else {
                    continue;
                };
                if !baseline && (payload.get("turn_id").is_none() || turn == Some(&started)) {
                    completed.push(started);
                    if completed.len() >= MAX_EVENTS {
                        more = offset < length;
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    let cursor = Cursor {
        origin,
        offset,
        modified,
        length,
        boundary: boundary(&mut file, offset)?,
        running,
        skip_fragment,
        more,
    };
    ensure!(
        file.metadata()?.len() >= length,
        "rollout truncated during read"
    );
    Ok((cursor, completed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{Connection, params};
    use serde_json::json;
    use std::io::Write;

    fn record(kind: &str, turn: &str) -> String {
        json!({"type":"event_msg","payload":{"type":kind,"turn_id":turn}}).to_string()
    }

    type Fixture = (tempfile::TempDir, Codex, Vec<(Uuid, PathBuf)>);

    fn fixture(count: usize) -> Result<Fixture> {
        let home = tempfile::tempdir()?;
        let sessions = home.path().join("sessions");
        std::fs::create_dir(&sessions)?;
        let db = Connection::open(home.path().join("state_5.sqlite"))?;
        db.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY,cwd TEXT,archived INTEGER,rollout_path TEXT,updated_at INTEGER,source TEXT,title TEXT);")?;
        let mut files = Vec::new();
        for n in 0..count {
            let thread = Uuid::new_v4();
            let path = sessions.join(format!("{thread}.jsonl"));
            let mut file = File::create(&path)?;
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":thread}})
            )?;
            writeln!(file, "{}", record("task_started", "old"))?;
            writeln!(file, "{}", record("task_complete", "old"))?;
            writeln!(file, "{}", record("task_started", "running"))?;
            db.execute(
                "INSERT INTO threads VALUES (?1,'project',0,?2,?3,'cli','chat')",
                params![
                    thread.to_string(),
                    path.to_str().unwrap(),
                    i64::try_from(n)?
                ],
            )?;
            files.push((thread, path));
        }
        let codex = Codex::new(home.path().to_owned());
        Ok((home, codex, files))
    }

    #[tokio::test]
    async fn notifications_require_an_observed_start_and_a_complete_matching_record() -> Result<()>
    {
        let (_dir, codex, files) = fixture(1)?;
        let (thread, path) = &files[0];
        let mut scanner = CompletionScanner::default();
        assert!(scanner.poll(&codex).await?.is_empty());
        let mut file = File::options().append(true).open(path)?;
        let record_text = record("task_complete", "running");
        write!(file, "{}", &record_text[..12])?;
        assert!(scanner.poll(&codex).await?.is_empty());
        writeln!(file, "{}", &record_text[12..])?;
        writeln!(file, "{}", record("task_complete", "running"))?;
        writeln!(file, "{}", record("task_started", "interrupted"))?;
        writeln!(file, "{}", record("turn_aborted", "interrupted"))?;
        writeln!(file, "{}", record("task_complete", "interrupted"))?;
        writeln!(file, "{}", record("task_started", "new"))?;
        writeln!(file, "{}", record("task_complete", "new"))?;
        assert_eq!(
            scanner.poll(&codex).await?,
            vec![(*thread, "running".to_owned()), (*thread, "new".to_owned())]
        );
        assert!(scanner.poll(&codex).await?.is_empty());
        writeln!(file, "{}", record("task_started", "wrong"))?;
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"wrong","thread_id":Uuid::new_v4()}})
        )?;
        assert!(scanner.poll(&codex).await?.is_empty());
        drop(file);
        std::fs::write(
            path,
            format!(
                "{}\n{}\n{}\n",
                json!({"type":"session_meta","payload":{"id":thread}}),
                record("task_started", "copied"),
                record("task_complete", "copied")
            ),
        )?;
        assert!(scanner.poll(&codex).await?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn cold_history_has_a_reserved_slot_among_eight_changed_threads() -> Result<()> {
        let (_dir, codex, files) = fixture(9)?;
        let mut scanner = CompletionScanner::default();
        assert!(scanner.poll(&codex).await?.is_empty());
        assert_eq!(
            scanner
                .threads
                .values()
                .filter(|row| row.cursor.is_some())
                .count(),
            READ_BUDGET
        );
        for (_, path) in &files {
            let mut file = File::options().append(true).open(path)?;
            writeln!(file, "{}", record("task_complete", "running"))?;
        }
        assert_eq!(scanner.poll(&codex).await?.len(), 7);
        assert!(scanner.threads.values().all(|row| row.cursor.is_some()));
        assert_eq!(scanner.poll(&codex).await?.len(), 1);
        assert!(scanner.poll(&codex).await?.is_empty());
        Ok(())
    }
}
