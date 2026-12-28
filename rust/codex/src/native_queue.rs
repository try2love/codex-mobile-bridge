//! Display only: neither source is a Bridge submission receipt.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ROWS: usize = 1024;

#[derive(Serialize)]
pub struct NativeQueueRow {
    id: String,
    text: String,
    attachments: Vec<String>,
    at: Option<f64>,
}

fn source(home: &Path, name: &str) -> Result<Option<PathBuf>> {
    let path = home.join(name);
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        meta => {
            let meta = meta?;
            ensure!(
                meta.is_file() && !meta.is_symlink() && path.canonicalize()? == path,
                "invalid native queue source"
            );
            Ok(Some(path))
        }
    }
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value]> {
    match value.get(key) {
        None => Ok(&[]),
        Some(v) => v.as_array().map(Vec::as_slice).context("invalid list"),
    }
}

fn row(
    id: &str,
    text: &str,
    attachments: Vec<&str>,
    created: Option<i64>,
) -> Result<NativeQueueRow> {
    ensure!(
        !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control),
        "invalid queue id"
    );
    let (header, body) = super::history::desktop_prompt(text);
    let mut lines = header.lines().peekable();
    let pasted = header.starts_with("# Files pasted by the user:");
    let mut files = Vec::new();
    while let Some(line) = lines.next() {
        if let Some((name, path)) = line.strip_prefix("## ").and_then(|l| l.rsplit_once(": "))
            && !path.trim().is_empty()
            && lines.peek().map(|l| l.trim()) != Some("Image attachment: true")
        {
            files.push(if pasted { path.trim() } else { name.trim() });
        }
    }
    let mut unique = HashSet::new();
    let attachments = files
        .into_iter()
        .chain(attachments)
        .filter_map(|s| s.rsplit(['/', '\\']).next())
        .filter(|s| !s.is_empty() && unique.insert(*s))
        .map(str::to_owned)
        .collect();
    Ok(NativeQueueRow {
        id: id.into(),
        text: body.into(),
        attachments,
        at: created.filter(|n| *n > 0).map(|n| n as f64 / 1000.0),
    })
}

pub(crate) fn read(home: &Path, thread: Uuid) -> Result<Vec<NativeQueueRow>> {
    ensure!(!thread.is_nil(), "invalid thread");
    let home = home.canonicalize()?;
    let thread = thread.to_string();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    if let Some(path) = source(&home, "queue_1.sqlite")? {
        for suffix in ["-wal", "-shm", "-journal"] {
            source(&home, &format!("queue_1.sqlite{suffix}"))?;
        }
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(Duration::from_millis(100))?;
        db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
        let mut query = db.prepare("SELECT id, payload_json, created_at_ms FROM queued_items WHERE thread_id=?1 ORDER BY queue_order,id LIMIT ?2")?;
        let mut cursor = query.query(rusqlite::params![thread, (MAX_ROWS + 1) as i64])?;
        let mut remaining = MAX_BYTES;
        while let Some(record) = cursor.next()? {
            ensure!(rows.len() < MAX_ROWS, "queue too large");
            let id = record.get_ref(0)?.as_str()?;
            let payload = record.get_ref(1)?.as_bytes()?;
            remaining = remaining
                .checked_sub(payload.len())
                .context("queue too large")?;
            let data: Value = serde_json::from_slice(payload)?;
            let user = &data["UserInput"];
            let inputs = user["content"].as_array().context("missing input")?;
            let mut text = Vec::new();
            let mut images = Vec::new();
            for input in inputs {
                ensure!(input.is_object(), "invalid input");
                match input["type"].as_str() {
                    Some("text") => text.push(input["text"].as_str().context("missing text")?),
                    Some("image" | "localImage") => images.push(
                        input["path"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("图片"),
                    ),
                    _ => (),
                }
            }
            rows.push(row(
                id,
                &text.join("\n"),
                images,
                record.get_ref(2)?.as_i64().ok(),
            )?);
            seen.insert(id.to_owned());
            if let Some(client) = user["client_id"].as_str() {
                seen.insert(client.to_owned());
            }
        }
    }
    if let Some(path) = source(&home, ".codex-global-state.json")? {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_BYTES, "state too large");
        let state: Value = serde_json::from_slice(&bytes)?;
        ensure!(state.is_object(), "invalid state");
        if let Some(queue) = state.get("queued-follow-ups") {
            ensure!(queue.is_object(), "invalid queue");
            for item in list(queue, &thread)? {
                let id = item.get("id").context("missing id")?;
                let Some(id) = id.as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let Some(text) = item.get("text").map_or(Some(""), Value::as_str) else {
                    continue;
                };
                let submission = &item["submission"];
                ensure!(
                    submission.is_null() || submission.is_object(),
                    "invalid submission"
                );
                if seen.contains(id)
                    || item["clientUserMessageId"]
                        .as_str()
                        .is_some_and(|client| seen.contains(client))
                    || submission.get("hostId").is_some_and(|host| host != "local")
                    || matches!(
                        submission["status"].as_str(),
                        Some("sending" | "outcome-unknown")
                    )
                {
                    continue;
                }
                ensure!(rows.len() < MAX_ROWS, "queue too large");
                let ctx = &item["context"];
                ensure!(ctx.is_null() || ctx.is_object(), "invalid context");
                let mut files = Vec::new();
                for file in list(ctx, "fileAttachments")? {
                    ensure!(file.is_object(), "invalid file");
                    if let Some(name) = file["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| file["path"].as_str())
                    {
                        files.push(name);
                    }
                }
                for image in list(ctx, "imageAttachments")? {
                    ensure!(image.is_object(), "invalid image");
                    files.push(
                        image["localPath"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("图片"),
                    );
                }
                rows.push(row(id, text, files, item["createdAt"].as_i64())?);
                seen.insert(id.to_owned());
            }
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn durable_then_desktop_in_native_order_no_remote_unknown_duplicates_or_paths() -> Result<()> {
        let home = tempfile::tempdir()?;
        let thread = Uuid::new_v4();
        let db_path = home.path().join("queue_1.sqlite");
        let db = Connection::open(&db_path)?;
        db.execute_batch("CREATE TABLE queued_items(id TEXT, payload_json TEXT, created_at_ms INTEGER, thread_id TEXT, queue_order INTEGER)")?;
        for (id, order, tid) in [
            ("b", 2, thread),
            ("a", 1, thread),
            ("other", 0, Uuid::new_v4()),
        ] {
            let payload = json!({"UserInput":{"client_id":format!("cid-{id}"),"content":[
                {"type":"text","text":"# Files mentioned by the user:\n## file: C:/private/name\n## My request:\r\nask"},
                {"type":"text","text":id},{"type":"localImage","path":"C:\\private\\pic.png"},{"type":"image"}]}});
            db.execute(
                "INSERT INTO queued_items VALUES(?1,?2,1200,?3,?4)",
                rusqlite::params![id, payload.to_string(), tid.to_string(), order],
            )?;
        }
        drop(db);
        let original = fs::read(&db_path)?;
        let state = home.path().join(".codex-global-state.json");
        fs::write(&state,json!({"queued-follow-ups":{(thread.to_string()):[
            {"id":"b"},{"id":"dup","clientUserMessageId":"cid-a"},
            {"id":"late","text":"first","createdAt":2000},
            {"id":"early","text":"# Files pasted by the user:\n## file: /private/file.pdf\n## My request:\nsecond","context":{"fileAttachments":[{"path":"C:/private/file.pdf"}],"imageAttachments":[{"localPath":"/private/image.png"}]}},
            {"id":"early"},{"id":"sending","submission":{"status":"sending"}},
            {"id":"unknown","submission":{"status":"outcome-unknown"}},
            {"id":"remote","submission":{"hostId":"remote:other"}}]}}).to_string())?;
        let rows = serde_json::to_value(read(home.path(), thread)?)?;
        assert_eq!(
            rows,
            json!([
            {"id":"a","text":"ask\na","attachments":["file","pic.png","图片"],"at":1.2},
            {"id":"b","text":"ask\nb","attachments":["file","pic.png","图片"],"at":1.2},
            {"id":"late","text":"first","attachments":[],"at":2.0},
            {"id":"early","text":"second","attachments":["file.pdf","image.png"],"at":null}])
        );
        assert_eq!(fs::read(db_path)?, original);
        fs::write(&state, "{")?;
        assert!(read(home.path(), thread).is_err());
        Ok(())
    }

    #[test]
    fn missing_is_empty_but_corruption_and_directories_fail_closed() -> Result<()> {
        let home = tempfile::tempdir()?;
        let id = Uuid::new_v4();
        let path = home.path();
        assert!(read(path, id)?.is_empty());
        assert_eq!(fs::read_dir(path)?.count(), 0);
        fs::create_dir(path.join(".codex-global-state.json"))?;
        assert!(read(path, id).is_err());
        fs::remove_dir(path.join(".codex-global-state.json"))?;
        fs::write(path.join("queue_1.sqlite"), "invalid")?;
        assert!(read(path, id).is_err());
        Ok(())
    }
}
