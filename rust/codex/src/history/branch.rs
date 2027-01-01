//! Paginated forks and edits store only the new suffix. A history_base names
//! a physical rollout, which can predate the logical thread's current file.
use super::{
    History, HistoryPage, Session, checked_path, decode_cursor, encode_cursor, file_stamp, history,
    is_line_start, page, previous_record_start, recorded_turns,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_SEGMENTS: usize = 32;

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: String,
    ordinal: Option<u64>,
    payload: Metadata,
}

#[derive(Deserialize)]
struct Metadata {
    id: Uuid,
    cwd: Option<String>,
    model_provider: Option<String>,
    history_mode: Option<String>,
    forked_from_id: Option<Uuid>,
    forked_from_ordinal_exclusive: Option<u64>,
    history_base: Option<Base>,
}

#[derive(Deserialize)]
struct Base {
    thread_id: Uuid,
    end_ordinal_exclusive: u64,
    end_byte_offset: u64,
}

struct Segment {
    session: Session,
    path: PathBuf,
    stamp: String,
    length: u64,
    end: u64,
    start: u64,
}

impl Segment {
    fn cursor(&self, key: &[u8; 32], offset: u64) -> String {
        encode_cursor(key, self.session.id, &self.stamp, offset)
    }
}

pub(crate) struct Branch {
    // Newest first. Offsets and public cursors count from the oldest prefix.
    segments: Vec<Segment>,
    stamp: String,
    length: u64,
}

// A revert keeps the session id and gives its new rollout a separate UUID.
// Only the latter is unique for row offsets and history_base references.
pub(super) fn rollout_id(path: &Path, owner: Uuid) -> Uuid {
    let Some((base, suffix)) = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplit_once('_'))
    else {
        return owner;
    };
    if base.starts_with("rollout-") && base.ends_with(&format!("-{owner}")) {
        return Uuid::parse_str(suffix).unwrap_or(owner);
    }
    owner
}

fn prefix_file(root: &Path, indexed: PathBuf, owner: Uuid, id: Uuid) -> Result<PathBuf> {
    let indexed = checked_path(root, indexed)?;
    if rollout_id(&indexed, owner) == id {
        return Ok(indexed);
    }
    let suffix = if id == owner {
        format!("-{owner}.jsonl")
    } else {
        format!("-{owner}_{id}.jsonl")
    };
    // The timestamp in the filename changes on revert. Never pick the most
    // recent file or accept a path supplied by a rollout or HTTP request.
    let directory = indexed.parent().context("missing rollout directory")?;
    let mut found = None;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(&suffix))
        {
            ensure!(
                entry.file_type()?.is_file() && found.is_none(),
                "ambiguous rollout prefix"
            );
            let path = checked_path(root, entry.path())?;
            ensure!(path.parent() == Some(directory), "rollout prefix moved");
            found = Some(path);
        }
    }
    found.context("missing rollout prefix")
}

fn verify_end(file: &mut File, header: u64, base: &Base) -> Result<()> {
    let end = base.end_byte_offset;
    ensure!(
        end <= file.metadata()?.len() && is_line_start(file, end, header)?,
        "invalid fork boundary"
    );
    let start = previous_record_start(file, end, header)?.context("empty fork prefix")?;
    file.seek(SeekFrom::Start(start))?;
    let last: serde_json::Value = serde_json::from_reader(file.take(end - start))?;
    ensure!(
        last["ordinal"].as_u64().and_then(|n| n.checked_add(1)) == Some(base.end_ordinal_exclusive),
        "fork record boundary changed"
    );
    Ok(())
}

impl Branch {
    pub(crate) fn open(
        root: &Path,
        child: &Session,
        path: &Path,
        lookup: impl Fn(Uuid) -> Result<(Session, PathBuf)>,
    ) -> Result<Option<Self>> {
        let mut segments = Vec::<Segment>::new();
        let mut base: Option<Base> = None;
        let mut hash = Sha256::new();
        let mut session = child.clone();
        let mut path = path.to_owned();
        loop {
            path = checked_path(root, path)?;
            let physical = rollout_id(&path, session.id);
            ensure!(
                segments.len() < MAX_SEGMENTS && !segments.iter().any(|s| s.path == path),
                "invalid fork ancestry"
            );
            let mut file = File::open(&path)?;
            let mut line = String::new();
            let size = BufReader::new((&mut file).take(1024 * 1024)).read_line(&mut line)?;
            let header: Header = serde_json::from_str(&line)?;
            let meta = header.payload;
            ensure!(
                header.kind == "session_meta" && meta.id == session.id,
                "rollout identity mismatch"
            );
            if meta.history_base.is_none() && segments.is_empty() {
                return Ok(None);
            }
            ensure!(
                meta.history_mode.as_deref() == Some("paginated")
                    && meta
                        .model_provider
                        .as_ref()
                        .is_none_or(|provider| provider == &session.model_provider)
                    && meta
                        .cwd
                        .as_deref()
                        .is_none_or(|cwd| bridge_app::same_rpc_cwd(cwd, &session.cwd)),
                "invalid history origin"
            );
            let length = file.metadata()?.len();
            let end = if let Some(prefix) = base {
                ensure!(
                    prefix.thread_id == physical
                        && header
                            .ordinal
                            .is_some_and(|n| n < prefix.end_ordinal_exclusive),
                    "fork origin changed"
                );
                verify_end(&mut file, size as u64, &prefix)?;
                prefix.end_byte_offset
            } else {
                length
            };
            let stamp = file_stamp(&mut file, &path)?;
            hash.update(session.id.as_bytes());
            hash.update(stamp.as_bytes());
            hash.update(end.to_le_bytes());
            segments.push(Segment {
                session,
                path,
                stamp,
                length,
                end,
                start: 0,
            });
            let Some(prefix) = meta.history_base else {
                break;
            };
            let cut = prefix.end_ordinal_exclusive;
            ensure!(
                header.ordinal == Some(cut) && !prefix.thread_id.is_nil(),
                "invalid history cut"
            );
            let fork = match (meta.forked_from_id, meta.forked_from_ordinal_exclusive) {
                (Some(parent), Some(boundary))
                    if !parent.is_nil() && parent != meta.id && boundary <= cut =>
                {
                    (boundary == cut).then_some(parent)
                }
                (None, None) => None,
                _ => anyhow::bail!("inconsistent fork metadata"),
            };
            let indexed;
            if let Some(parent) = fork {
                // A nested fork may refer to an earlier ancestor directly. A
                // revision UUID, however, has no separate threads row.
                (session, indexed) = lookup(prefix.thread_id).or_else(|_| lookup(parent))?;
            } else {
                ensure!(physical != meta.id, "missing revert revision");
                (session, indexed) = lookup(meta.id)?;
            }
            path = prefix_file(root, indexed, session.id, prefix.thread_id)?;
            ensure!(
                session.model_provider == child.model_provider
                    && bridge_app::same_rpc_cwd(&session.cwd, &child.cwd),
                "fork project or provider changed"
            );
            base = Some(prefix);
        }
        let mut length = 0u64;
        for segment in segments.iter_mut().rev() {
            segment.start = length;
            length = length
                .checked_add(segment.end)
                .context("history size overflow")?;
        }
        Ok(Some(Self {
            segments,
            stamp: hex::encode(hash.finalize()),
            length,
        }))
    }

    fn cursor(&self, key: &[u8; 32], offset: u64) -> String {
        encode_cursor(key, self.segments[0].session.id, &self.stamp, offset)
    }

    fn locate(&self, key: &[u8; 32], token: &str) -> Option<(&Segment, u64)> {
        let offset = decode_cursor(
            key,
            token,
            self.segments[0].session.id,
            &self.stamp,
            self.length,
        )?;
        let segment = self.segments.iter().find(|s| s.start < offset)?;
        Some((segment, offset - segment.start))
    }

    pub(crate) fn record(&self, key: &[u8; 32], cursor: &mut String) -> Result<(Session, PathBuf)> {
        let (segment, offset) = self.locate(key, cursor).context("fork cursor changed")?;
        ensure!(offset < segment.end, "record outside fork prefix");
        *cursor = segment.cursor(key, offset);
        Ok((segment.session.clone(), segment.path.clone()))
    }

    pub(crate) fn page(
        &self,
        root: &Path,
        key: &[u8; 32],
        before: Option<&str>,
        limit: u16,
    ) -> Result<HistoryPage> {
        let child = &self.segments[0];
        let head = rollout_id(&child.path, child.session.id);
        let position = before.and_then(|token| self.locate(key, token));
        let (segment, end) = position.unwrap_or((child, child.end));
        let token = (end < segment.length).then(|| segment.cursor(key, end));
        let mut result = page(
            root,
            segment.session.clone(),
            segment.path.clone(),
            token.as_deref(),
            limit,
            key,
        )?;
        // A reset of a physical page would otherwise expose the parent's tail.
        if result.reset || result.epoch != format!("codex.{}", &segment.stamp[..24]) {
            return Ok(HistoryPage {
                session: child.session.clone(),
                rollout_id: Some(head),
                context_usage: None,
                rows: Vec::new(),
                epoch: format!("codex.{}", &self.stamp[..24]),
                before: None,
                has_more: false,
                reset: true,
            });
        }
        result.reset = before.is_some() && position.is_none();
        result.epoch = format!("codex.{}", &self.stamp[..24]);
        result.session = child.session.clone();
        result.rollout_id = Some(head);
        if segment.start != child.start {
            result.context_usage = None;
        }
        for row in &mut result.rows {
            ensure!(row.order < end, "record outside fork prefix");
            row.order += segment.start;
            row.cursor = self.cursor(key, row.order);
        }
        result.before = if let Some(token) = result.before {
            let offset = decode_cursor(key, &token, segment.session.id, &segment.stamp, end)
                .context("invalid fork page")?;
            Some(self.cursor(key, segment.start + offset))
        } else {
            (segment.start > 0).then(|| self.cursor(key, segment.start))
        };
        result.has_more = result.before.is_some();
        Ok(result)
    }

    pub(crate) fn load(&self, root: &Path, limit: u16) -> Result<History> {
        let mut remaining = limit.clamp(1, 100);
        let mut recent = VecDeque::new();
        let mut more = false;
        for segment in &self.segments {
            let (mut turns, older) = recorded_turns(
                root,
                segment.session.id,
                segment.path.clone(),
                remaining,
                Some(segment.end),
            )?;
            remaining -= turns.len() as u16;
            turns.append(&mut recent);
            recent = turns;
            if older || remaining == 0 {
                more = older || segment.start > 0;
                break;
            }
        }
        Ok(history(self.segments[0].session.clone(), recent, more))
    }
}
