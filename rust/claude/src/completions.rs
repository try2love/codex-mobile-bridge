//! Observe explicit Claude CLI turn ends in new records only.
use super::{ClaudeCliStore, SavedFile, gateway_id};
use anyhow::Result;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use uuid::Uuid;

const WINDOW: u64 = 1024 * 1024;
const READ_BUDGET: usize = 8;

#[derive(Default)]
pub struct ClaudeCompletionScanner {
    sessions: HashMap<Uuid, Observed>,
    round: u64,
}

#[derive(Default)]
struct Observed {
    attempted: u64,
    cursor: Option<Cursor>,
}

struct Cursor {
    file: SavedFile,
    offset: u64,
    tail: [u8; 32],
    skip_fragment: bool,
    more: bool,
}

impl ClaudeCompletionScanner {
    pub fn poll(&mut self, store: &ClaudeCliStore) -> Result<Vec<(String, Uuid)>> {
        let mut files = store.active_files()?;
        let mut counts = HashMap::new();
        for file in &files {
            *counts.entry(file.native_id).or_insert(0usize) += 1;
        }
        files.retain(|f| !f.native_id.is_nil() && counts[&f.native_id] == 1);
        files.sort_unstable_by_key(|f| (std::cmp::Reverse(f.stamp.modified_ns), f.native_id));
        files.truncate(100);
        let mut next = HashMap::new();
        let mut pending = Vec::new();
        for file in files {
            let observed = self.sessions.remove(&file.native_id).unwrap_or_default();
            let ready = observed.cursor.as_ref().is_some_and(|cursor| {
                !cursor.more && cursor.file.path == file.path && cursor.file.stamp == file.stamp
            });
            let attempted = observed.attempted;
            next.insert(file.native_id, observed);
            if !ready {
                pending.push((attempted, file));
            }
        }
        self.sessions = next;
        self.round = self.round.saturating_add(1);
        pending.sort_by_key(|(attempted, _)| *attempted);
        let mut events = Vec::new();
        for (_, file) in pending.into_iter().take(READ_BUDGET) {
            let id = file.native_id;
            let observed = self.sessions.get_mut(&id).unwrap();
            observed.attempted = self.round;
            let previous = observed.cursor.take();
            if let Ok((cursor, completed)) = inspect(store, file, previous.as_ref()) {
                observed.cursor = Some(cursor);
                events.extend(
                    completed
                        .into_iter()
                        .map(|event| (gateway_id(&store.origin, id), event)),
                );
            }
        }
        Ok(events)
    }
}

fn tail(file: &mut File, length: u64) -> Result<([u8; 32], bool)> {
    let size = length.min(4096);
    file.seek(SeekFrom::Start(length - size))?;
    let mut bytes = vec![0; size as usize];
    file.read_exact(&mut bytes)?;
    Ok((
        Sha256::digest(&bytes).into(),
        length != 0 && !bytes.ends_with(b"\n"),
    ))
}

fn inspect(
    store: &ClaudeCliStore,
    file: SavedFile,
    previous: Option<&Cursor>,
) -> Result<(Cursor, Vec<Uuid>)> {
    let mut input = store.open_saved(&file)?;
    store.confirm_unchanged(&file, &input)?;
    let length = file.stamp.len;
    let (digest, partial) = tail(&mut input, length)?;
    let mut events = Vec::new();
    let mut cursor = Cursor {
        offset: length,
        file,
        tail: digest,
        skip_fragment: partial,
        more: false,
    };
    let Some(old) = previous else {
        return Ok((cursor, events));
    };
    let stamp = &old.file.stamp;
    if old.file.path != cursor.file.path
        || stamp.device != cursor.file.stamp.device
        || stamp.inode != cursor.file.stamp.inode
        || length < stamp.len
        || (length == stamp.len && *stamp != cursor.file.stamp)
        || tail(&mut input, stamp.len)?.0 != old.tail
    {
        return Ok((cursor, events));
    }
    input.seek(SeekFrom::Start(old.offset))?;
    let mut bytes = vec![0; (length - old.offset).min(WINDOW) as usize];
    input.read_exact(&mut bytes)?;
    cursor.offset = old.offset;
    cursor.skip_fragment = old.skip_fragment;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if !line.ends_with(b"\n") {
            // Retry an incomplete line after append. Skip overlong records in bounded steps.
            if line.len() as u64 == WINDOW || cursor.skip_fragment {
                cursor.offset += line.len() as u64;
                cursor.skip_fragment = true;
            }
            break;
        }
        cursor.offset += line.len() as u64;
        if std::mem::take(&mut cursor.skip_fragment) {
            continue;
        }
        if let Some(event) = completion(line, cursor.file.native_id) {
            events.push(event);
            if events.len() == 32 {
                break;
            }
        }
    }
    cursor.more = cursor.offset < length
        && (old.offset + (bytes.len() as u64) < length || events.len() == 32);
    store.confirm_unchanged(&cursor.file, &input)?;
    Ok((cursor, events))
}

fn completion(line: &[u8], session: Uuid) -> Option<Uuid> {
    let event: Value = serde_json::from_slice(line).ok()?;
    if event["type"] != "assistant"
        || event["sessionId"] != session.to_string()
        || !matches!(event.get("isSidechain"), None | Some(Value::Bool(false)))
        || !matches!(
            event.get("isApiErrorMessage"),
            None | Some(Value::Bool(false))
        )
        || event["message"]["role"] != "assistant"
        || event["message"]["stop_reason"] != "end_turn"
    {
        return None;
    }
    Uuid::parse_str(event["uuid"].as_str()?)
        .ok()
        .filter(|id| !id.is_nil())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, io::Write};

    fn finished(session: Uuid, event: Uuid) -> Value {
        json!({"type":"assistant", "sessionId":session,"uuid":event,
            "message":{"role":"assistant","stop_reason":"end_turn","content":"private"}})
    }

    #[test]
    fn claude_completion_requires_an_explicit_main_turn_for_the_selected_file() {
        let session = Uuid::new_v4();
        for field in ["isSidechain", "isApiErrorMessage"] {
            let mut row = finished(session, Uuid::new_v4());
            row[field] = json!(true);
            assert!(completion(row.to_string().as_bytes(), session).is_none());
        }
        for reason in [json!("tool_use"), json!("max_tokens"), Value::Null] {
            let mut row = finished(session, Uuid::new_v4());
            row["message"]["stop_reason"] = reason;
            assert!(completion(row.to_string().as_bytes(), session).is_none());
        }
        for row in [
            finished(session, Uuid::nil()),
            finished(Uuid::new_v4(), Uuid::new_v4()),
        ] {
            assert!(completion(row.to_string().as_bytes(), session).is_none());
        }
    }

    #[test]
    fn claude_completion_ignores_baselines_replacements_and_duplicate_sources() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = ClaudeCliStore::new(root.path(), "fixture");
        let project = root.path().join("projects/first");
        fs::create_dir_all(&project)?;
        let session = Uuid::new_v4();
        let id = format!("claude:fixture:{session}");
        let path = project.join(format!("{session}.jsonl"));
        let mut scanner = ClaudeCompletionScanner::default();
        fs::write(&path, format!("{}\n", finished(session, Uuid::new_v4())))?;
        assert!(scanner.poll(&store)?.is_empty());
        let event = Uuid::new_v4();
        let mut file = fs::OpenOptions::new().append(true).open(&path)?;
        write!(file, "{}", finished(session, event))?;
        assert!(scanner.poll(&store)?.is_empty());
        writeln!(file)?;
        assert_eq!(scanner.poll(&store)?, vec![(id.clone(), event)]);
        assert!(scanner.poll(&store)?.is_empty());
        drop(file);
        fs::write(
            &path,
            format!("{}\n", finished(session, Uuid::new_v4())).repeat(4),
        )?;
        assert!(scanner.poll(&store)?.is_empty());
        let other = root.path().join("projects/second");
        fs::create_dir_all(&other)?;
        fs::copy(&path, other.join(path.file_name().unwrap()))?;
        assert!(store.verify_notification_session(&id).is_err());
        assert!(store.saved_history(&id, None, 1).is_err());
        assert!(scanner.poll(&store)?.is_empty());
        Ok(())
    }

    #[test]
    fn claude_completion_drains_the_event_budget_and_skips_oversized_records() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = ClaudeCliStore::new(root.path(), "fixture");
        let project = root.path().join("projects/first");
        fs::create_dir_all(&project)?;
        let session = Uuid::new_v4();
        let mut file = File::create(project.join(format!("{session}.jsonl")))?;
        let mut scanner = ClaudeCompletionScanner::default();
        assert!(scanner.poll(&store)?.is_empty());
        file.write_all(&vec![b' '; WINDOW as usize + 1])?;
        writeln!(file, "{}", finished(session, Uuid::new_v4()))?;
        for _ in 0..33 {
            writeln!(file, "{}", finished(session, Uuid::new_v4()))?;
        }
        assert!(scanner.poll(&store)?.is_empty());
        assert_eq!(scanner.poll(&store)?.len(), 32);
        assert_eq!(scanner.poll(&store)?.len(), 1);
        assert!(scanner.poll(&store)?.is_empty());
        Ok(())
    }
}
