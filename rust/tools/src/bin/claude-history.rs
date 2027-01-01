//! Read-only Claude Code raw-event paging experiment; not a rendered timeline.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const DEFAULT_BYTE_BUDGET: u64 = 2 * 1024 * 1024;
const BLOCK_SIZE: u64 = 65_536;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Cursor {
    identity: String,
    stamp: [u128; 4],
    offset: u64,
}

fn file_stamp(file: &fs::File) -> Result<[u128; 4]> {
    let meta = file.metadata()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok([
            u128::from(meta.dev()),
            u128::from(meta.ino()),
            u128::from(meta.len()),
            mtime_ns,
        ])
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let created_ns = meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Ok([
            u128::from(meta.file_attributes()),
            created_ns,
            u128::from(meta.len()),
            mtime_ns,
        ])
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok([0, 0, u128::from(meta.len()), mtime_ns])
    }
}

fn event_page(
    path: &Path,
    scope: &str,
    limit: usize,
    cursor: Option<&Cursor>,
    byte_budget: u64,
) -> Result<Value> {
    ensure!(
        !scope.is_empty() && (1..=100).contains(&limit),
        "Explicit source identity and bounded page size required"
    );
    ensure!(!path.is_symlink(), "unexpected transcript symlink");
    let resolved = fs::canonicalize(path)?;
    let mut stream = fs::File::open(&resolved)?;
    let stamp = file_stamp(&stream)?;
    let file_size = u64::try_from(stamp[2])?;
    let mut identity_input = Vec::with_capacity(scope.len() + 1 + resolved.as_os_str().len());
    identity_input.extend_from_slice(scope.as_bytes());
    identity_input.push(0);
    identity_input.extend_from_slice(resolved.to_string_lossy().as_bytes());
    let identity = hex::encode(Sha256::digest(&identity_input));

    let mut end = file_size;
    if let Some(cur) = cursor {
        ensure!(
            cur.identity == identity && cur.stamp == stamp,
            "History identity or file changed; refresh the recent page"
        );
        ensure!(cur.offset <= file_size, "Invalid file cursor");
        end = cur.offset;
        if end > 0 && end != file_size {
            stream.seek(SeekFrom::Start(end - 1))?;
            let mut byte = [0u8; 1];
            stream.read_exact(&mut byte)?;
            ensure!(
                byte[0] == b'\n',
                "Cursor must point to a complete record boundary"
            );
        }
    }

    let mut pos = end;
    let mut pending: Vec<u8> = Vec::new();
    let mut read_bytes: u64 = 0;
    let mut events: Vec<Value> = Vec::new();
    let mut boundary: u64 = 0;

    while pos > 0 || !pending.is_empty() {
        if pos > 0 {
            let remaining_budget = byte_budget.saturating_sub(read_bytes);
            let size = BLOCK_SIZE.min(pos).min(remaining_budget);
            ensure!(
                size > 0,
                "Page scan exceeded byte budget; no full-file fallback"
            );
            pos -= size;
            stream.seek(SeekFrom::Start(pos))?;
            let mut block = vec![0u8; usize::try_from(size)?];
            let mut got = 0;
            while got < block.len() {
                let n = stream.read(&mut block[got..])?;
                if n == 0 {
                    bail!("History changed during read");
                }
                got += n;
            }
            read_bytes += size;
            block.extend_from_slice(&pending);
            pending = block;
        }

        let mut parts: Vec<&[u8]> = Vec::new();
        let mut line_start = 0;
        let bytes = &pending;
        let mut idx = 0;
        while idx < bytes.len() {
            if bytes[idx] == b'\n' {
                parts.push(&bytes[line_start..=idx]);
                line_start = idx + 1;
            } else if bytes[idx] == b'\r' {
                if idx + 1 < bytes.len() && bytes[idx + 1] == b'\n' {
                    parts.push(&bytes[line_start..=idx + 1]);
                    idx += 1;
                    line_start = idx + 1;
                } else {
                    parts.push(&bytes[line_start..=idx]);
                    line_start = idx + 1;
                }
            }
            idx += 1;
        }
        if line_start < bytes.len() {
            parts.push(&bytes[line_start..]);
        }

        let keep = if pos > 0 && !parts.is_empty() {
            parts.remove(0).to_vec()
        } else {
            Vec::new()
        };

        let parts_len: u64 = parts.iter().map(|p| p.len() as u64).sum();
        let mut offset = pos + (keep.len() as u64) + parts_len;
        for line in parts.into_iter().rev() {
            offset -= line.len() as u64;
            if line.iter().all(|b| b.is_ascii_whitespace()) {
                continue;
            }
            let event: Value = serde_json::from_slice(line)?;
            let kind = event.get("type").and_then(Value::as_str);
            let sidechain = event
                .get("isSidechain")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !matches!(kind, Some("user" | "assistant")) || sidechain {
                continue;
            }
            events.push(event);
            boundary = offset;
            if events.len() >= limit {
                break;
            }
        }
        pending = keep;
        if events.len() >= limit {
            break;
        }
    }

    ensure!(file_stamp(&stream)? == stamp, "History changed during read");
    events.reverse();
    let next_cursor = if events.len() == limit && boundary > 0 {
        Some(Cursor {
            identity,
            stamp,
            offset: boundary,
        })
    } else {
        None
    };

    Ok(json!({
        "events": events,
        "cursor": next_cursor,
        "bytesRead": read_bytes,
        "sourceBytes": file_size,
        "readOnly": true,
        "authoritativeState": false,
    }))
}

fn main() -> Result<()> {
    let usage = "Usage: claude-history --path FILE --scope SCOPE [--limit N] [--cursor JSON] [--byte-budget BYTES]";
    let mut path: Option<PathBuf> = None;
    let mut scope: Option<String> = None;
    let mut limit: usize = 20;
    let mut cursor: Option<Cursor> = None;
    let mut budget: u64 = DEFAULT_BYTE_BUDGET;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{usage}");
                return Ok(());
            }
            "--path" => path = Some(PathBuf::from(args.next().context(usage)?)),
            "--scope" => scope = Some(args.next().context(usage)?),
            "--limit" => limit = args.next().context(usage)?.parse()?,
            "--cursor" => cursor = Some(serde_json::from_str(&args.next().context(usage)?)?),
            "--byte-budget" => budget = args.next().context(usage)?.parse()?,
            _ => bail!("{usage}"),
        }
    }
    let page = event_page(
        &path.context(usage)?,
        &scope.context(usage)?,
        limit,
        cursor.as_ref(),
        budget,
    )?;
    println!("{}", serde_json::to_string_pretty(&page)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn fixture_transcript() -> Result<(tempfile::TempDir, PathBuf)> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&base)?;
        let temp = tempfile::tempdir_in(base)?;
        let path = temp.path().join("history.jsonl");
        let mut buf = Vec::new();
        for i in 0..3000 {
            let role = if i % 2 != 0 { "user" } else { "assistant" };
            let row = json!({
                "type": role,
                "uuid": i.to_string(),
                "message": { "content": format!("中文 😀 {}", "x".repeat(100)) }
            });
            writeln!(buf, "{row}")?;
        }
        fs::write(&path, buf)?;
        Ok((temp, path))
    }

    #[test]
    fn recent_and_older_unicode_do_not_read_full_file() -> Result<()> {
        let (_tmp, path) = fixture_transcript()?;
        let first = event_page(
            &path,
            "computer/account/profile",
            20,
            None,
            DEFAULT_BYTE_BUDGET,
        )?;
        let cur: Cursor = serde_json::from_value(first["cursor"].clone())?;
        let second = event_page(
            &path,
            "computer/account/profile",
            20,
            Some(&cur),
            DEFAULT_BYTE_BUDGET,
        )?;
        let first_ids: Vec<String> = first["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["uuid"].as_str().unwrap().to_owned())
            .collect();
        let second_ids: Vec<String> = second["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["uuid"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            first_ids,
            (2980..3000).map(|i| i.to_string()).collect::<Vec<_>>()
        );
        assert_eq!(
            second_ids,
            (2960..2980).map(|i| i.to_string()).collect::<Vec<_>>()
        );
        assert!(first["bytesRead"].as_u64().unwrap() * 4 < first["sourceBytes"].as_u64().unwrap());
        assert!(
            first["events"][0]["message"]["content"]
                .as_str()
                .unwrap()
                .contains("中文")
        );
        Ok(())
    }

    #[test]
    fn cursor_isolation_and_mutation_rejected() -> Result<()> {
        let (_tmp, path) = fixture_transcript()?;
        let first = event_page(&path, "A", 20, None, DEFAULT_BYTE_BUDGET)?;
        let cur: Cursor = serde_json::from_value(first["cursor"].clone())?;
        assert!(event_page(&path, "B", 20, Some(&cur), DEFAULT_BYTE_BUDGET).is_err());

        let mut f = fs::OpenOptions::new().append(true).open(&path)?;
        f.write_all(b"{\"type\":\"user\",\"uuid\":\"new\"}\n")?;
        drop(f);
        assert!(event_page(&path, "A", 20, Some(&cur), DEFAULT_BYTE_BUDGET).is_err());
        Ok(())
    }

    #[test]
    fn oversized_record_has_no_silent_empty_or_full_fallback() -> Result<()> {
        let (_tmp, path) = fixture_transcript()?;
        fs::write(
            &path,
            format!(
                "{}\n",
                json!({"type": "assistant", "message": "x".repeat(100_000)})
            ),
        )?;
        let err = event_page(&path, "A", 20, None, 1024).unwrap_err();
        assert!(err.to_string().contains("byte budget"), "{err}");
        Ok(())
    }

    #[test]
    fn sidechain_excluded_and_oldest_page_exhausted() -> Result<()> {
        let (_tmp, path) = fixture_transcript()?;
        let rows = [
            json!({"type": "metadata"}),
            json!({"type": "user", "uuid": "main"}),
            json!({"type": "assistant", "uuid": "side", "isSidechain": true}),
            json!({"type": "progress", "uuid": "progress"}),
        ];
        let mut content = String::new();
        for r in rows {
            content.push_str(&r.to_string());
            content.push('\n');
        }
        fs::write(&path, content)?;
        let page = event_page(&path, "A", 20, None, DEFAULT_BYTE_BUDGET)?;
        let ids: Vec<&str> = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["uuid"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["main"]);
        assert!(page["cursor"].is_null());
        Ok(())
    }
}
