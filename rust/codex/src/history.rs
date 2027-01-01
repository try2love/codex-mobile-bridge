use anyhow::{Context, Result, ensure};
use bridge_domain::subagents::{MAX_TURNS, SavedMessage, SavedTurn, Status};
use bridge_domain::{
    Activity, ActivityFile, CommandAction, History, HistoryContext, HistoryOutcome, HistoryPage,
    HistoryRole, HistoryRow, LocalImageReference, Message, Session, Text, Turn,
};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub(super) mod branch;
pub(super) mod files;
mod images;
mod turn_items;
use turn_items::TurnItems;

const WINDOW: u64 = 8 * 1024 * 1024;
const PAGE_BYTES: usize = 192 * 1024;
const TEXT_PREVIEW_BYTES: usize = 6_000;
pub(super) const TEXT_DETAIL_CHARS: usize = 6_000;
const ACTIVITY_PREVIEW_CHARS: usize = 6_000;
const MAX_ACTIVITY_FILES: usize = 128;
const MAX_ACTIVITY_PATH_CHARS: usize = 4_096;
const MAX_COMMAND_ACTIONS: usize = 64;
const MAX_RECORD_LINE_BYTES: usize = WINDOW as usize;
const MAX_ALIGNMENT_BACKTRACK_BYTES: u64 = WINDOW * 2;
const CURSOR_MAX_BYTES: usize = 1_024;
type HmacSha256 = Hmac<Sha256>;

pub fn checked_path(root: &Path, path: PathBuf) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    ensure!(
        path.starts_with(root.join("sessions")) || path.starts_with(root.join("archived_sessions")),
        "outside session directory"
    );
    ensure!(
        path.extension().is_some_and(|ext| ext == "jsonl") && path.is_file(),
        "invalid rollout"
    );
    Ok(path)
}

pub fn load(root: &Path, session: Session, path: PathBuf, limit: u16) -> Result<History> {
    let (recent, has_more) = recorded_turns(root, session.id, path, limit, None)?;
    Ok(history(session, recent, has_more))
}

fn history(session: Session, recent: VecDeque<RecordedTurn>, has_more: bool) -> History {
    let turns = recent
        .into_iter()
        .map(|turn| Turn {
            id: turn.id,
            items: turn.items.into_iter().map(|(message, _)| message).collect(),
        })
        .collect();
    History {
        session,
        turns,
        has_more,
    }
}

struct RecordedTurn {
    id: String,
    status: Option<Status>,
    first_input_time: Option<String>,
    items: Vec<(Message, Option<String>)>,
}

pub(super) fn subagent_turns(
    root: &Path,
    id: uuid::Uuid,
    path: PathBuf,
) -> Result<(Vec<SavedTurn>, bool)> {
    let (recent, has_more) = recorded_turns(root, id, path, MAX_TURNS as u16, None)?;
    let turns = recent
        .into_iter()
        .map(|turn| SavedTurn {
            id: turn.id,
            status: turn.status,
            messages: turn
                .items
                .into_iter()
                .filter_map(|(message, timestamp)| {
                    let (id, kind, role, text) = match message {
                        Message::UserMessage { id, content, .. } => {
                            let text = content
                                .into_iter()
                                .map(|Text::Text { text }| text)
                                .collect::<String>();
                            (id, "userMessage".into(), HistoryRole::User, text)
                        }
                        Message::AgentMessage { id, text } => {
                            (id, "agentMessage".into(), HistoryRole::Assistant, text)
                        }
                        Message::ReasoningMessage { id, text } => {
                            (id, "reasoning".into(), HistoryRole::Activity, text)
                        }
                        Message::ActivityMessage { id, activity } => {
                            let text = activity_text(&activity);
                            (id, activity.kind, HistoryRole::Activity, text)
                        }
                    };
                    (!text.is_empty()).then_some(SavedMessage {
                        id,
                        kind,
                        role,
                        text,
                        timestamp,
                    })
                })
                .collect(),
        })
        .collect();
    Ok((turns, !has_more))
}

pub(super) fn open_rollout(path: &Path, thread: uuid::Uuid) -> Result<File> {
    let mut file = File::open(path)?;
    let mut header = String::new();
    BufReader::new((&mut file).take(1024 * 1024)).read_line(&mut header)?;
    let meta: Value = serde_json::from_str(&header)?;
    ensure!(
        meta["type"] == "session_meta" && meta["payload"]["id"] == thread.to_string(),
        "rollout identity mismatch"
    );
    Ok(file)
}

fn recorded_turns(
    root: &Path,
    thread: uuid::Uuid,
    path: PathBuf,
    limit: u16,
    end: Option<u64>,
) -> Result<(VecDeque<RecordedTurn>, bool)> {
    let mut file = open_rollout(&checked_path(root, path)?, thread)?;
    let available = file.metadata()?.len();
    let length = end.unwrap_or(available);
    ensure!(length <= available, "rollout truncated");
    let offset = length.saturating_sub(WINDOW);
    file.seek(SeekFrom::Start(offset))?;
    let mut input = BufReader::new(file.take(length - offset));
    let skipped = if offset != 0 {
        input.skip_until(b'\n')?
    } else {
        0
    };
    let mut turns = VecDeque::new();
    let mut calls = TurnItems::new(thread);
    let mut has_more = offset != 0;
    let limit = usize::from(limit.clamp(1, 100));
    let mut cursor = offset + skipped as u64;
    let mut line = String::new();
    loop {
        line.clear();
        let bytes = input.read_line(&mut line)?;
        if bytes == 0 {
            break;
        }
        cursor += bytes as u64;
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        check_thread(&record["payload"], thread)?;
        let projected = calls.observe(&record);
        let payload = projected.as_ref().unwrap_or(&record["payload"]);
        let started = record["type"] == "event_msg" && payload["type"] == "task_started";
        if started || record["type"] == "turn_context" {
            if let Some(turn) = payload["turn_id"].as_str()
                && turns
                    .back()
                    .is_none_or(|previous: &RecordedTurn| previous.id != turn)
            {
                turns.push_back(RecordedTurn {
                    id: turn.into(),
                    status: started.then_some(Status::InProgress),
                    first_input_time: if started { timestamp(&record) } else { None },
                    items: Vec::new(),
                });
                if turns.len() > limit {
                    turns.pop_front();
                    has_more = true;
                }
            }
            continue;
        }
        let Some(turn) = turns.back_mut() else {
            continue;
        };
        if record["type"] == "event_msg"
            && payload
                .get("turn_id")
                .is_none_or(|id| id == turn.id.as_str())
        {
            match payload["type"].as_str() {
                Some("task_complete") => turn.status = Some(Status::Completed),
                Some("turn_aborted") => turn.status = Some(Status::Interrupted),
                _ => {}
            }
        }
        if projected.is_none() && !direct_item(&record) {
            continue;
        }
        if payload["type"] == "reasoning" {
            let Some(text) = reasoning_summary(payload) else {
                continue;
            };
            let id = payload["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("reasoning-{cursor}"));
            turn.items
                .push((Message::ReasoningMessage { id, text }, timestamp(&record)));
            continue;
        }
        if let Some(activity) = project_activity(payload) {
            let id = payload["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("activity-{cursor}"));
            turn.items.push((
                Message::ActivityMessage { id, activity },
                timestamp(&record),
            ));
            continue;
        }
        if payload["type"] != "message" {
            continue;
        }
        let text = message_text(payload).unwrap_or_default();
        let local_images = local_images(payload);
        if text.is_empty() && local_images.is_empty() {
            continue;
        }
        let id = payload["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("rollout-{cursor}"));
        let message = match payload["role"].as_str() {
            Some("user") => Message::UserMessage {
                id,
                content: vec![Text::Text { text }],
                local_images,
            },
            Some("assistant") => Message::AgentMessage { id, text },
            _ => continue,
        };
        let mut time = timestamp(&record);
        if matches!(message, Message::UserMessage { .. }) {
            time = time.or(turn.first_input_time.take());
        }
        turn.items.push((message, time));
    }
    ensure!(
        length <= WINDOW || !turns.is_empty(),
        "no complete turn in bounded history window"
    );
    Ok((turns, has_more))
}

fn timestamp(record: &Value) -> Option<String> {
    record["timestamp"]
        .as_str()
        .filter(|value| {
            (20..=40).contains(&value.len())
                && value.as_bytes().get(10) == Some(&b'T')
                && value
                    .bytes()
                    .all(|ch| ch.is_ascii_digit() || b"-+T:Z.".contains(&ch))
        })
        .map(str::to_owned)
}

pub fn page(
    root: &Path,
    session: Session,
    path: PathBuf,
    before: Option<&str>,
    limit: u16,
    cursor_key: &[u8; 32],
) -> Result<HistoryPage> {
    let path = checked_path(root, path)?;
    let rollout = branch::rollout_id(&path, session.id);
    let mut file = File::open(&path)?;
    let length = file.metadata()?.len();
    let stamp = file_stamp(&mut file, &path)?;
    file.seek(SeekFrom::Start(0))?;
    let mut header = String::new();
    let header_end = BufReader::new((&mut file).take(1024 * 1024)).read_line(&mut header)? as u64;
    ensure!(header_end > 0, "rollout header missing");
    let meta: Value = serde_json::from_str(&header)?;
    ensure!(
        meta["type"] == "session_meta" && meta["payload"]["id"] == session.id.to_string(),
        "rollout identity mismatch"
    );
    let epoch = format!("codex.{}", &stamp[..24]);
    let mut reset = false;
    let end = match before {
        Some(token) => match decode_cursor(cursor_key, token, session.id, &stamp, length).or(
            decode_legacy_cursor(&mut file, token, session.id, &epoch, length, header_end)?,
        ) {
            Some(offset) if is_line_start(&mut file, offset, header_end)? => offset,
            _ => {
                reset = true;
                length
            }
        },
        None => length,
    };
    let window_start = page_window_start(&mut file, end, header_end)?;
    if window_start == end && end > header_end {
        let record_start = previous_record_start(&mut file, end, header_end)?
            .context("rollout record exceeds bounded history window")?;
        ensure!(
            record_start > header_end,
            "single rollout record exceeds history window"
        );
        let before = Some(encode_cursor(cursor_key, session.id, &stamp, record_start));
        return Ok(HistoryPage {
            session,
            rollout_id: Some(rollout),
            context_usage: None,
            rows: Vec::new(),
            epoch,
            before,
            has_more: true,
            reset,
        });
    }
    ensure!(
        window_start < end || end == header_end,
        "rollout record exceeds history window"
    );
    let scan_start =
        previous_turn_start(&mut file, window_start, header_end)?.unwrap_or(window_start);
    file.seek(SeekFrom::Start(scan_start))?;
    let limit = usize::from(limit.clamp(1, 100));
    let mut reader = BufReader::new((&mut file).take(end.saturating_sub(scan_start)));
    let mut recent = VecDeque::<HistoryRow>::with_capacity(limit + 1);
    let mut has_more = window_start > header_end;
    let mut cursor = scan_start;
    let mut turn_id: Option<String> = None;
    let mut timing = HistoryContext::default();
    let mut context_usage = None;
    let mut calls = TurnItems::new(session.id);
    let mut line = String::new();
    loop {
        line.clear();
        let start = cursor;
        let bytes = read_line_bounded(&mut reader, &mut line, MAX_RECORD_LINE_BYTES)?;
        if bytes == 0 {
            break;
        }
        cursor = cursor.saturating_add(bytes as u64);
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        check_thread(&record["payload"], session.id)?;
        let projected = calls.observe(&record);
        let payload = projected.as_ref().unwrap_or(&record["payload"]);
        if (record["type"] == "event_msg" && payload["type"] == "task_started")
            || record["type"] == "turn_context"
        {
            let id = payload["turn_id"].as_str().filter(|id| {
                !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
            });
            if record["type"] == "event_msg" || id != turn_id.as_deref() {
                timing = HistoryContext::default();
                if record["type"] == "event_msg" {
                    timing.started_at = timestamp(&record);
                }
                turn_id = id.map(str::to_owned);
            }
            if record["type"] == "turn_context" {
                timing.model = payload["model"]
                    .as_str()
                    .filter(|name| {
                        !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
                    })
                    .map(str::to_owned);
                timing.effort = payload["effort"]
                    .as_str()
                    .filter(|effort| {
                        matches!(
                            *effort,
                            "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
                        )
                    })
                    .map(str::to_owned);
            }
            continue;
        }
        if record["type"] == "event_msg" && payload["type"] == "token_count" {
            let info = &payload["info"];
            if let Some(usage) = bridge_app::normalize_context_usage(
                info["last_token_usage"]["total_tokens"].as_i64(),
                info["model_context_window"].as_i64(),
                true,
            ) && let Some(context_window) = usage.context_window
                && usage.used_tokens < 1 << 53
                && context_window < 1 << 53
            {
                context_usage = Some(bridge_domain::HistoryUsage {
                    used_tokens: usage.used_tokens,
                    context_window,
                });
            }
            continue;
        }
        if projected.is_none()
            && record["type"] == "event_msg"
            && let Some(turn) = turn_id.as_deref()
            && timing.outcome.is_none()
            && payload
                .get("turn_id")
                .is_none_or(|value| value.as_str() == Some(turn))
        {
            timing.outcome = match payload["type"].as_str() {
                Some("task_complete") => Some(HistoryOutcome::Completed),
                Some("turn_aborted") => Some(HistoryOutcome::Interrupted),
                _ => continue,
            };
            timing.completed_at = timestamp(&record);
            // Older rollouts omit phase. Only a completed turn ending in a
            // reply can fold its preceding process in the original timeline.
            if matches!(timing.outcome, Some(HistoryOutcome::Completed))
                && let Some(last) = recent.back_mut()
                && last.turn_id == turn
                && matches!(last.role, HistoryRole::Assistant)
                && last.phase.is_none()
            {
                last.phase = Some(bridge_domain::HistoryPhase::FinalAnswer);
            }
            for row in recent
                .iter_mut()
                .rev()
                .take_while(|row| row.turn_id == turn)
            {
                row.context.outcome = timing.outcome;
                row.context.completed_at.clone_from(&timing.completed_at);
            }
            continue;
        }
        if start < window_start {
            continue;
        }
        if projected.is_none() && !direct_item(&record) {
            continue;
        }
        timing.timestamp = timestamp(&record);
        if payload["type"] == "reasoning" {
            let Some(turn_id) = turn_id.as_ref() else {
                continue;
            };
            let Some(text) = reasoning_summary(payload) else {
                continue;
            };
            let id = payload["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("reasoning-{start}"));
            recent.push_back(HistoryRow {
                key: row_key(rollout, start),
                id,
                turn_id: turn_id.clone(),
                role: HistoryRole::Activity,
                phase: None,
                context: timing.clone(),
                text: text.clone(),
                version: text_version(&text),
                order: start,
                cursor: encode_cursor(cursor_key, session.id, &stamp, start),
                truncated: false,
                body_chars: None,
                body_hash: None,
                images: Vec::new(),
                activity: None,
            });
            if recent.len() > limit {
                recent.pop_front();
                has_more = true;
            }
            continue;
        }
        if let Some(activity) = project_activity(payload) {
            let Some(turn_id) = turn_id.as_ref() else {
                continue;
            };
            let id = payload["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("activity-{start}"));
            let text = activity_text(&activity);
            let images = images::references(payload);
            let truncated = activity_truncated(&activity)
                || (!images.is_empty() && activity.kind != "imageGeneration");
            recent.push_back(HistoryRow {
                key: row_key(rollout, start),
                id,
                turn_id: turn_id.clone(),
                role: HistoryRole::Activity,
                phase: None,
                context: timing.clone(),
                text,
                version: payload_version(payload),
                order: start,
                cursor: encode_cursor(cursor_key, session.id, &stamp, start),
                truncated,
                images,
                activity: Some(activity),
                body_chars: None,
                body_hash: None,
            });
            if recent.len() > limit {
                recent.pop_front();
                has_more = true;
            }
            continue;
        }
        if payload["type"] != "message" {
            continue;
        }
        let Some(role) = (match payload["role"].as_str() {
            Some("user") => Some(HistoryRole::User),
            Some("assistant") => Some(HistoryRole::Assistant),
            _ => None,
        }) else {
            continue;
        };
        let Some(turn_id) = turn_id.as_ref() else {
            continue;
        };
        let Some(text) = message_text(payload) else {
            continue;
        };
        let images = images::references(payload);
        if text.is_empty() && images.is_empty() {
            continue;
        }
        let truncated = text.len() > TEXT_PREVIEW_BYTES;
        let mut preview_end = text.len().min(TEXT_PREVIEW_BYTES);
        while !text.is_char_boundary(preview_end) {
            preview_end -= 1;
        }
        let id = payload["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("rollout-{start}"));
        let mut context = timing.clone();
        if let Some(input) = user_input(payload, turn_id) {
            context.user_input_hash = Some(Sha256::digest(input.as_bytes()).into());
        }
        recent.push_back(HistoryRow {
            key: row_key(rollout, start),
            id,
            turn_id: turn_id.clone(),
            role,
            context,
            phase: match (role, payload["phase"].as_str()) {
                (HistoryRole::Assistant, Some("commentary")) => {
                    Some(bridge_domain::HistoryPhase::Commentary)
                }
                (HistoryRole::Assistant, Some("final_answer")) => {
                    Some(bridge_domain::HistoryPhase::FinalAnswer)
                }
                _ => None,
            },
            text: text[..preview_end].to_owned(),
            version: if images.is_empty() {
                text_version(&text)
            } else {
                payload_version(payload)
            },
            order: start,
            cursor: encode_cursor(cursor_key, session.id, &stamp, start),
            truncated,
            images,
            activity: None,
            body_chars: Some(text.chars().count()),
            body_hash: Some(text_version(&text)),
        });
        if recent.len() > limit {
            recent.pop_front();
            has_more = true;
        }
    }
    let mut rows: Vec<_> = recent.into();
    while rows.len() > 1 && serde_json::to_vec(&rows)?.len() > PAGE_BYTES {
        rows.remove(0);
        has_more = true;
    }
    let before = if has_more {
        rows.first()
            .map(|row| row.cursor.clone())
            .or_else(|| Some(encode_cursor(cursor_key, session.id, &stamp, window_start)))
    } else {
        None
    };
    Ok(HistoryPage {
        session,
        rollout_id: Some(rollout),
        context_usage: context_usage.filter(|_| end == length),
        rows,
        epoch,
        before,
        has_more,
        reset,
    })
}

// ImageView and generation evidence comes only from checked completion events.
fn direct_item(record: &Value) -> bool {
    record["type"] == "response_item"
        && !matches!(
            record["payload"]["type"].as_str(),
            Some("ImageView" | "imageView" | "imageGeneration")
        )
}

fn checked_record(
    root: &Path,
    session: &Session,
    path: PathBuf,
    cursor: &str,
    cursor_key: &[u8; 32],
) -> Result<(u64, Value)> {
    let path = checked_path(root, path)?;
    let mut file = File::open(&path)?;
    let length = file.metadata()?.len();
    let stamp = file_stamp(&mut file, &path)?;
    file.seek(SeekFrom::Start(0))?;
    let mut header = String::new();
    let header_end = BufReader::new((&mut file).take(1024 * 1024)).read_line(&mut header)? as u64;
    ensure!(header_end > 0, "rollout header missing");
    let meta: Value = serde_json::from_str(&header)?;
    ensure!(
        meta["type"] == "session_meta" && meta["payload"]["id"] == session.id.to_string(),
        "rollout identity mismatch"
    );
    let offset = decode_cursor(cursor_key, cursor, session.id, &stamp, length)
        .context("history cursor changed")?;
    ensure!(
        is_line_start(&mut file, offset, header_end)?,
        "history cursor changed"
    );
    file.seek(SeekFrom::Start(offset))?;
    let mut line = String::new();
    read_line_bounded(
        &mut BufReader::new(&mut file),
        &mut line,
        MAX_RECORD_LINE_BYTES,
    )?;
    let mut record: Value = serde_json::from_str(&line)?;
    check_thread(&record["payload"], session.id)?;
    let payload = if record["type"] == "event_msg"
        || matches!(
            record["payload"]["type"].as_str(),
            Some("function_call_output" | "custom_tool_call_output")
        ) {
        turn_items::detail(&mut file, session.id, header_end, offset, &record)?
    } else {
        ensure!(direct_item(&record), "history row changed");
        record["payload"].take()
    };
    Ok((offset, payload))
}

pub(super) fn read_image<T>(
    root: &Path,
    session: &Session,
    path: PathBuf,
    cursor_key: &[u8; 32],
    source: &ImageLocator,
    read: impl FnOnce(&bridge_domain::HistoryImage, Option<&str>) -> Result<T>,
) -> Result<T> {
    let (_, payload) = checked_record(root, session, path.clone(), &source.cursor, cursor_key)?;
    ensure!(
        payload_version(&payload) == source.version,
        "history image changed"
    );
    let parts = images::parts(&payload);
    let part = parts.get(source.index).context("history image removed")?;
    let result = read(&part.image, part.encoded)?;
    let path = checked_path(root, path)?;
    let mut file = File::open(&path)?;
    let stamp = file_stamp(&mut file, &path)?;
    ensure!(
        decode_cursor(
            cursor_key,
            &source.cursor,
            session.id,
            &stamp,
            file.metadata()?.len()
        )
        .is_some(),
        "history changed while reading image"
    );
    Ok(result)
}

#[derive(Clone)]
pub struct ImageLocator {
    pub cursor: String,
    pub version: String,
    pub index: usize,
}

pub fn detail<const CHARS: usize>(
    root: &Path,
    session: Session,
    path: PathBuf,
    cursor: &str,
    expected_version: &str,
    text_offset: usize,
    cursor_key: &[u8; 32],
) -> Result<bridge_domain::HistoryDetail> {
    let rollout = branch::rollout_id(&path, session.id);
    let (offset, payload) = checked_record(root, &session, path, cursor, cursor_key)?;
    let payload = &payload;
    let images = images::references(payload);
    let (text, activity_lengths) = if payload["type"] == "message" {
        (message_text(payload).context("history row changed")?, None)
    } else if is_activity_type(payload["type"].as_str()) {
        let (input, output) = activity_body(payload).context("history row changed")?;
        let lengths = activity_lengths(&input, &output);
        (combine_activity_text(&input, &output), Some(lengths))
    } else {
        anyhow::bail!("history row changed");
    };
    let version = if activity_lengths.is_some() || !images.is_empty() {
        payload_version(payload)
    } else {
        text_version(&text)
    };
    ensure!(version == expected_version, "history row changed");
    let character_count = text.chars().count();
    ensure!(
        text_offset <= character_count,
        "invalid history detail offset"
    );
    let chunk = text
        .chars()
        .skip(text_offset)
        .take(CHARS)
        .collect::<String>();
    let next_offset = text_offset + chunk.chars().count();
    Ok(bridge_domain::HistoryDetail {
        key: row_key(rollout, offset),
        version,
        offset: text_offset,
        next: (next_offset < character_count).then_some(next_offset),
        text: chunk,
        images,
        activity_input_length: activity_lengths.map(|(input, _)| input),
        activity_output_offset: activity_lengths.map(|(_, output)| output),
    })
}

fn is_activity_type(kind: Option<&str>) -> bool {
    matches!(
        kind,
        Some(
            "commandExecution"
                | "fileChange"
                | "FileChange"
                | "mcpToolCall"
                | "dynamicToolCall"
                | "ImageView"
                | "imageGeneration"
        )
    )
}

fn project_activity(payload: &Value) -> Option<Activity> {
    let kind = payload["type"].as_str()?;
    let status = safe_status(payload["status"].as_str());
    match kind {
        "commandExecution" => {
            let (input, output) = activity_body(payload)?;
            let (text, _) = preview_text(&input);
            let (output, _) = preview_text(&output);
            let command_actions = payload["commandActions"]
                .as_array()
                .into_iter()
                .flatten()
                .take(MAX_COMMAND_ACTIONS)
                .map(|action| CommandAction {
                    action_type: action["type"].as_str().map(str::to_owned),
                })
                .collect();
            Some(Activity {
                kind: kind.into(),
                title: "执行命令".into(),
                text,
                output,
                exit_code: payload["exitCode"]
                    .as_i64()
                    .or_else(|| payload["exit_code"].as_i64()),
                status,
                tool_name: None,
                activity_type: None,
                activity_files: Vec::new(),
                command_actions,
            })
        }
        "fileChange" | "FileChange" => {
            let changes = if status
                .as_deref()
                .is_some_and(|value| matches!(value, "failed" | "declined" | "inProgress"))
            {
                Vec::new()
            } else {
                project_file_changes(payload)
            };
            let text = changes
                .iter()
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            Some(Activity {
                kind: "fileChange".into(),
                title: "文件变更".into(),
                text,
                output: String::new(),
                exit_code: None,
                status,
                tool_name: None,
                activity_type: Some(file_activity_type(payload)),
                activity_files: changes,
                command_actions: Vec::new(),
            })
        }
        "mcpToolCall" | "dynamicToolCall" | "ImageView" | "imageGeneration" => {
            let tool = payload["tool"]
                .as_str()
                .or_else(|| payload["toolName"].as_str())
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned);
            let tool_name = match (payload["server"].as_str(), tool.as_deref()) {
                (Some(server), Some(tool)) if !server.is_empty() => {
                    Some(format!("{server}.{tool}").chars().take(160).collect())
                }
                (_, Some(tool)) => Some(tool.chars().take(160).collect()),
                _ => None,
            };
            Some(Activity {
                kind: kind.into(),
                title: match kind {
                    "ImageView" => "图片预览".into(),
                    "imageGeneration" => "生成图片".into(),
                    _ => tool_name.clone().unwrap_or_else(|| "工具调用".into()),
                },
                text: String::new(),
                output: String::new(),
                exit_code: None,
                status,
                tool_name,
                activity_type: None,
                activity_files: Vec::new(),
                command_actions: Vec::new(),
            })
        }
        _ => None,
    }
}

fn activity_body(payload: &Value) -> Option<(String, String)> {
    if !matches!(payload["type"].as_str(), Some("commandExecution")) {
        return Some((String::new(), String::new()));
    }
    let input = match &payload["command"] {
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let output = payload["aggregatedOutput"]
        .as_str()
        .or_else(|| payload["aggregated_output"].as_str())
        .unwrap_or_default()
        .to_owned();
    Some((input, output))
}

fn combine_activity_text(input: &str, output: &str) -> String {
    if output.is_empty() {
        input.to_owned()
    } else if input.is_empty() {
        output.to_owned()
    } else {
        format!("{input}\n\n{output}")
    }
}

fn activity_text(activity: &Activity) -> String {
    combine_activity_text(&activity.text, &activity.output)
}

fn activity_lengths(input: &str, output: &str) -> (usize, usize) {
    (
        input.chars().count(),
        input.chars().count() + usize::from(!output.is_empty()) * 2,
    )
}

fn activity_truncated(activity: &Activity) -> bool {
    activity.text.chars().count() >= ACTIVITY_PREVIEW_CHARS
        || activity.output.chars().count() >= ACTIVITY_PREVIEW_CHARS
}

fn preview_text(value: &str) -> (String, bool) {
    let mut end = value
        .char_indices()
        .nth(ACTIVITY_PREVIEW_CHARS)
        .map_or(value.len(), |(index, _)| index);
    let truncated = end < value.len();
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_owned(), truncated)
}

fn safe_status(status: Option<&str>) -> Option<String> {
    status
        .filter(|value| {
            matches!(
                *value,
                "inProgress"
                    | "completed"
                    | "failed"
                    | "declined"
                    | "interrupted"
                    | "cancelled"
                    | "canceled"
            )
        })
        .map(str::to_owned)
}

fn project_file_changes(payload: &Value) -> Vec<ActivityFile> {
    let mut files = Vec::new();
    let mut append = |path: &str, change: &Value| {
        if files.len() >= MAX_ACTIVITY_FILES || path.trim().is_empty() {
            return;
        }
        let path = path
            .chars()
            .take(MAX_ACTIVITY_PATH_CHARS)
            .collect::<String>();
        let operation = change_operation(change);
        let (added, removed) = change_counts(change, &operation);
        if let Some(existing) = files
            .iter_mut()
            .find(|file: &&mut ActivityFile| file.path == path)
        {
            existing.added = existing.added.saturating_add(added);
            existing.removed = existing.removed.saturating_add(removed);
        } else {
            files.push(ActivityFile {
                path,
                added,
                removed,
            });
        }
    };
    match &payload["changes"] {
        Value::Array(changes) => {
            for change in changes {
                if let Some(path) = change["path"].as_str() {
                    append(path, change);
                }
            }
        }
        Value::Object(changes) => {
            for (path, change) in changes {
                append(change["path"].as_str().unwrap_or(path), change);
            }
        }
        _ => {}
    }
    files
}

fn file_activity_type(payload: &Value) -> String {
    let mut types = BTreeSet::new();
    let mut visit = |change: &Value| {
        let operation = change_operation(change);
        let category = match operation.as_str() {
            "add" => "file-create",
            "delete" => "file-delete",
            "update-move" => "file-move",
            "update" => "file-edit",
            _ => "file-diff",
        };
        types.insert(category);
    };
    match &payload["changes"] {
        Value::Array(changes) => changes.iter().for_each(&mut visit),
        Value::Object(changes) => changes.values().for_each(&mut visit),
        _ => {}
    }
    if types.len() == 1 {
        types.into_iter().next().unwrap_or("file-diff").into()
    } else {
        "file-diff".into()
    }
}

fn change_operation(change: &Value) -> String {
    let native = change["kind"]["type"]
        .as_str()
        .or_else(|| change["type"].as_str())
        .unwrap_or_default();
    if native == "update"
        && change["move_path"]
            .as_str()
            .is_some_and(|path| !path.is_empty())
    {
        "update-move".into()
    } else {
        native.into()
    }
}

fn change_counts(change: &Value, operation: &str) -> (u64, u64) {
    if matches!(operation, "add" | "delete") {
        if let Some(content) = change["content"].as_str() {
            let count = content.lines().count() as u64;
            return if operation == "add" {
                (count, 0)
            } else {
                (0, count)
            };
        }
        if let Some(diff) = change["diff"].as_str() {
            let count = diff.lines().count() as u64;
            return if operation == "add" {
                (count, 0)
            } else {
                (0, count)
            };
        }
    }
    let diff = change["diff"]
        .as_str()
        .or_else(|| change["unified_diff"].as_str())
        .unwrap_or_default();
    let mut added = 0_u64;
    let mut removed = 0_u64;
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            added = added.saturating_add(1);
        } else if line.starts_with('-') {
            removed = removed.saturating_add(1);
        }
    }
    (added, removed)
}

fn payload_version(payload: &Value) -> String {
    let bytes = serde_json::to_vec(payload).unwrap_or_default();
    hex::encode(&Sha256::digest(bytes)[..12])
}

pub(crate) fn check_thread(payload: &Value, thread: uuid::Uuid) -> Result<()> {
    for field in ["thread_id", "threadId"] {
        if let Some(value) = payload.get(field) {
            ensure!(
                value.as_str() == Some(thread.to_string().as_str()),
                "unexpected thread"
            );
        }
    }
    Ok(())
}

// The rollout includes harness-supplied messages with role=user. Only the
// native user text can be matched to thread/items/list for an edit.
fn user_input<'a>(payload: &'a Value, turn: &str) -> Option<&'a str> {
    let meta = &payload["internal_chat_message_metadata_passthrough"];
    if payload["role"] != "user" || meta["turn_id"] != turn {
        return None;
    }
    let parts = payload["content"].as_array()?;
    let kinds = meta["content_item_kinds"].as_array()?;
    let origins = meta["content_item_metadata"].as_array()?;
    if parts.len() != kinds.len() || kinds.len() != origins.len() {
        return None;
    }
    let mut texts = kinds
        .iter()
        .enumerate()
        .filter(|(_, kind)| *kind == "user.text");
    let (index, _) = texts.next()?;
    if texts.next().is_some()
        || origins[index]["provenance"]["type"] != "user"
        || parts[index]["type"] != "input_text"
    {
        return None;
    }
    parts[index]["text"].as_str()
}

fn message_text(payload: &Value) -> Option<String> {
    if !matches!(payload["role"].as_str(), Some("user" | "assistant")) {
        return None;
    }
    if let Some(text) = payload["content"].as_str() {
        return Some(if payload["role"] == "user" {
            user_display_text(text)
        } else {
            text.to_owned()
        });
    }
    let content = payload["content"].as_array()?;
    let meta = &payload["internal_chat_message_metadata_passthrough"];
    if payload["role"] == "user" {
        if meta["content_item_kinds"] == serde_json::json!(["environments.environment_context"]) {
            return None;
        }
        if let Some(turn) = meta["turn_id"].as_str()
            && let Some(text) = user_input(payload, turn)
        {
            return Some(user_display_text(text));
        }
    }
    let text = content
        .iter()
        .filter(|part| {
            matches!(
                part["type"].as_str(),
                Some("input_text" | "output_text" | "text")
            )
        })
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Some(if payload["role"] == "user" {
        user_display_text(&text)
    } else {
        text
    })
}

fn reasoning_summary(payload: &Value) -> Option<String> {
    const MAX_SUMMARY_CHARS: usize = 4_000;
    let summary = payload["summary"].as_array()?;
    let mut text = summary
        .iter()
        .filter(|part| part["type"] == "summary_text")
        .filter_map(|part| part["text"].as_str())
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let end = text
        .char_indices()
        .nth(MAX_SUMMARY_CHARS)
        .map_or(text.len(), |(index, _)| index);
    text.truncate(end);
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn local_images(payload: &Value) -> Vec<LocalImageReference> {
    if payload["role"] != "user" {
        return Vec::new();
    }
    payload["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| matches!(part["type"].as_str(), Some("localImage" | "image")))
        .filter_map(|part| {
            part["path"]
                .as_str()
                .filter(|path| !path.trim().is_empty())
                .map(|path| LocalImageReference {
                    path: path.to_owned(),
                })
        })
        .take(10)
        .collect()
}

pub(crate) fn desktop_prompt(text: &str) -> (&str, &str) {
    let trimmed = text.trim_start();
    if ![
        "# Files mentioned by the user:",
        "# Files pasted by the user:",
    ]
    .iter()
    .any(|marker| trimmed.starts_with(marker))
    {
        return ("", text);
    }
    for (start, _) in trimmed.match_indices("\n## My request:") {
        let tail = &trimmed[start + "\n## My request:".len()..];
        if let Some(body) = tail
            .strip_prefix("\r\n")
            .or_else(|| tail.strip_prefix('\n'))
        {
            return (&trimmed[..start], body.trim_matches(['\r', '\n']));
        }
    }
    ("", text)
}

fn user_display_text(text: &str) -> String {
    desktop_prompt(text).1.to_owned()
}

fn read_line_bounded(reader: &mut impl BufRead, line: &mut String, limit: usize) -> Result<usize> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |position| position + 1);
        ensure!(bytes.len() + count <= limit, "rollout record exceeds limit");
        let complete = available[count - 1] == b'\n';
        bytes.extend_from_slice(&available[..count]);
        reader.consume(count);
        if complete {
            break;
        }
    }
    line.clear();
    let length = bytes.len();
    if length != 0 {
        *line = String::from_utf8(bytes)?;
    }
    Ok(length)
}

fn row_key(thread: uuid::Uuid, offset: u64) -> String {
    let mut hash = Sha256::new();
    hash.update(b"codex-rollout-row-v1\0");
    hash.update(thread.as_bytes());
    hash.update(offset.to_le_bytes());
    hex::encode(&hash.finalize()[..12])
}

fn text_version(text: &str) -> String {
    hex::encode(&Sha256::digest(text.as_bytes())[..12])
}

fn file_stamp(file: &mut File, path: &Path) -> Result<String> {
    let metadata = file.metadata()?;
    let length = metadata.len();
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut hash = Sha256::new();
    hash.update(b"codex-rollout-stamp-v1\0");
    hash.update(path.to_string_lossy().as_bytes());
    hash.update(length.to_le_bytes());
    hash.update(modified.to_le_bytes());
    for offset in [0, length / 2, length.saturating_sub(4_096)] {
        let count = (length - offset).min(4_096) as usize;
        file.seek(SeekFrom::Start(offset))?;
        let mut sample = vec![0; count];
        file.read_exact(&mut sample)?;
        hash.update(sample);
    }
    Ok(hex::encode(hash.finalize()))
}

fn cursor_tag(key: &[u8; 32], payload: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts a key of any length");
    mac.update(b"codex-rollout-cursor-v1\0");
    mac.update(payload);
    hex::encode(mac.finalize().into_bytes())
}

fn encode_cursor(key: &[u8; 32], thread: uuid::Uuid, stamp: &str, offset: u64) -> String {
    let payload = format!("{thread}|{stamp}|{offset}");
    format!(
        "v1.{}.{}",
        hex::encode(payload.as_bytes()),
        cursor_tag(key, payload.as_bytes())
    )
}

fn decode_cursor(
    key: &[u8; 32],
    token: &str,
    thread: uuid::Uuid,
    stamp: &str,
    length: u64,
) -> Option<u64> {
    if token.len() > CURSOR_MAX_BYTES {
        return None;
    }
    let mut token_parts = token.split('.');
    if token_parts.next()? != "v1" {
        return None;
    }
    let payload = hex::decode(token_parts.next()?).ok()?;
    let tag = token_parts.next()?;
    if token_parts.next().is_some() {
        return None;
    }
    let supplied_tag = hex::decode(tag).ok()?;
    let mut mac = HmacSha256::new_from_slice(key).ok()?;
    mac.update(b"codex-rollout-cursor-v1\0");
    mac.update(&payload);
    if mac.verify_slice(&supplied_tag).is_err() {
        return None;
    }
    let payload = std::str::from_utf8(&payload).ok()?;
    let mut fields = payload.split('|');
    if fields.next()? != thread.to_string() || fields.next()? != stamp {
        return None;
    }
    let offset = fields.next()?.parse::<u64>().ok()?;
    if fields.next().is_some() || offset == 0 || offset >= length {
        return None;
    }
    Some(offset)
}

fn decode_legacy_cursor(
    file: &mut File,
    token: &str,
    thread: uuid::Uuid,
    epoch: &str,
    length: u64,
    header_end: u64,
) -> Result<Option<u64>> {
    if token.len() > CURSOR_MAX_BYTES {
        return Ok(None);
    }
    let Some((cursor_epoch, key)) = token.rsplit_once('.') else {
        return Ok(None);
    };
    if cursor_epoch != epoch || key.len() != 24 || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Ok(None);
    }
    let start = page_window_start(file, length, header_end)?;
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::new((&mut *file).take(length.saturating_sub(start)));
    let mut cursor = start;
    let mut line = String::new();
    loop {
        line.clear();
        let line_start = cursor;
        let bytes = read_line_bounded(&mut reader, &mut line, MAX_RECORD_LINE_BYTES)?;
        if bytes == 0 {
            break;
        }
        cursor = cursor.saturating_add(bytes as u64);
        if row_key(thread, line_start) == key {
            return Ok(Some(line_start));
        }
    }
    Ok(None)
}

fn is_line_start(file: &mut File, offset: u64, header_end: u64) -> Result<bool> {
    if offset < header_end || offset == 0 {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(offset - 1))?;
    let mut previous = [0; 1];
    file.read_exact(&mut previous)?;
    Ok(previous[0] == b'\n')
}

fn page_window_start(file: &mut File, end: u64, header_end: u64) -> Result<u64> {
    let raw = end.saturating_sub(WINDOW).max(header_end);
    if raw == header_end || is_line_start(file, raw, header_end)? {
        return Ok(raw);
    }
    file.seek(SeekFrom::Start(raw))?;
    let mut reader = BufReader::new((&mut *file).take(end.saturating_sub(raw)));
    Ok(raw.saturating_add(reader.skip_until(b'\n')? as u64))
}

fn previous_record_start(file: &mut File, end: u64, header_end: u64) -> Result<Option<u64>> {
    let lower_bound = end
        .saturating_sub(MAX_ALIGNMENT_BACKTRACK_BYTES)
        .max(header_end);
    let mut search_end = end;
    if search_end > lower_bound {
        file.seek(SeekFrom::Start(search_end - 1))?;
        let mut last = [0; 1];
        file.read_exact(&mut last)?;
        if last[0] == b'\n' {
            search_end -= 1;
        }
    }
    while search_end > lower_bound {
        let start = search_end.saturating_sub(8_192).max(lower_bound);
        let mut chunk = vec![0; (search_end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut chunk)?;
        if let Some(position) = chunk.iter().rposition(|byte| *byte == b'\n') {
            return Ok(Some(start + position as u64 + 1));
        }
        search_end = start;
    }
    Ok((lower_bound == header_end).then_some(header_end))
}

fn previous_turn_start(file: &mut File, window_start: u64, header_end: u64) -> Result<Option<u64>> {
    let lower_bound = window_start.saturating_sub(WINDOW).max(header_end);
    let mut end = window_start;
    while end > lower_bound {
        let Some((line_start, line)) = previous_line(file, end)? else {
            break;
        };
        if line_start < lower_bound {
            break;
        }
        if let Ok(record) = serde_json::from_str::<Value>(&line) {
            let payload = &record["payload"];
            if ((record["type"] == "event_msg" && payload["type"] == "task_started")
                || record["type"] == "turn_context")
                && payload["turn_id"].as_str().is_some()
            {
                return Ok(Some(line_start));
            }
        }
        end = line_start;
    }
    Ok(None)
}

fn previous_line(file: &mut File, end: u64) -> Result<Option<(u64, String)>> {
    if end == 0 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(end - 1))?;
    let mut last = [0; 1];
    file.read_exact(&mut last)?;
    let content_end = if last[0] == b'\n' { end - 1 } else { end };
    let mut search_end = content_end;
    let line_start = loop {
        let start = search_end.saturating_sub(8_192);
        file.seek(SeekFrom::Start(start))?;
        let mut chunk = vec![0; (search_end - start) as usize];
        file.read_exact(&mut chunk)?;
        if let Some(position) = chunk.iter().rposition(|byte| *byte == b'\n') {
            break start + position as u64 + 1;
        }
        if start == 0 {
            break 0;
        }
        search_end = start;
    };
    if content_end.saturating_sub(line_start) > WINDOW {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(line_start))?;
    let mut bytes = vec![0; content_end.saturating_sub(line_start) as usize];
    file.read_exact(&mut bytes)?;
    Ok(String::from_utf8(bytes).ok().map(|line| (line_start, line)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::Source;
    use serde_json::json;
    use std::io::Write;
    use tempfile::TempDir;

    const CURSOR_KEY: [u8; 32] = [0x5a; 32];

    fn session(id: uuid::Uuid) -> Session {
        Session {
            id,
            title: "fixture".into(),
            cwd: "C:\\fixture".into(),
            source: Source::Cli,
            model_provider: "openai".into(),
            updated_at: 1,
        }
    }

    fn fixture(root: &Path, id: uuid::Uuid) -> PathBuf {
        let directory = root.join("sessions");
        std::fs::create_dir_all(&directory).unwrap();
        directory.join(format!("{id}.jsonl"))
    }

    fn write_header(file: &mut File, id: uuid::Uuid) {
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","payload":{"id":id.to_string()}})
        )
        .unwrap();
    }

    fn append_turn(file: &mut File, id: uuid::Uuid, number: usize, text: &str) {
        let turn_id = format!("turn-{number}");
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":turn_id,"thread_id":id.to_string()}})
        )
        .unwrap();
        for (role, message_id, content_type, content) in [
            (
                "user",
                format!("user-{number}"),
                "input_text",
                format!("question-{number}{text}"),
            ),
            (
                "assistant",
                format!("assistant-{number}"),
                "output_text",
                format!("answer-{number}{text}"),
            ),
        ] {
            writeln!(
                file,
                "{}",
                json!({"type":"response_item","payload":{"type":"message","id":message_id,"role":role,"content":[{"type":content_type,"text":content}]}})
            )
            .unwrap();
        }
    }

    fn write_transcript(path: &Path, id: uuid::Uuid, count: usize, filler_before: usize) {
        let mut file = File::create(path).unwrap();
        write_header(&mut file, id);
        writeln!(file, "malformed-json").unwrap();
        for number in 0..count {
            if number < filler_before {
                writeln!(
                    file,
                    "{}",
                    json!({"type":"fixture_padding","payload":{"data":"x".repeat(90 * 1024)}})
                )
                .unwrap();
            }
            append_turn(&mut file, id, number, "");
        }
    }

    fn read_page(
        root: &Path,
        path: &Path,
        id: uuid::Uuid,
        before: Option<&str>,
        limit: u16,
    ) -> HistoryPage {
        page(
            root,
            session(id),
            path.to_path_buf(),
            before,
            limit,
            &CURSOR_KEY,
        )
        .unwrap()
    }

    #[test]
    fn split_shell_output_requires_the_same_turn_call_and_signed_detail_version() {
        let root = TempDir::new().unwrap();
        let dir = root.path().canonicalize().unwrap();
        let id = uuid::Uuid::new_v4();
        let path = fixture(&dir, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        let call = |key: &str, name: &str| {
            json!({"type":"response_item", "payload":{
                "type":"function_call", "name":name, "call_id":key,
                "arguments":json!({"command":"echo ok", "env":"private-env"}).to_string()
            }})
        };
        let result = |key: &str, output: &str| {
            json!({"type":"response_item", "payload":{
                "type":"function_call_output", "call_id":key, "output":output, "metadata":"private-meta"
            }})
        };
        for record in [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"first"}}),
            call("old", "shell_command"),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"next"}}),
            result("old", "private-old"),
            call("dup", "shell_command"),
            call("dup", "other"),
            result("dup", "private-duplicate"),
            call("tool", "other"),
            call("ok", "shell_command"),
            result("tool", "private-tool"),
            result("ok", &"界".repeat(6100)),
            result("ok", "private-repeated"),
        ] {
            writeln!(file, "{record}").unwrap();
        }
        drop(file);
        let page = read_page(&dir, &path, id, None, 100);
        assert_eq!(page.rows.len(), 1);
        let row = &page.rows[0];
        assert_eq!(row.turn_id, "next");
        assert!(row.truncated && row.text.starts_with("echo ok\n\n界"));
        assert!(!serde_json::to_string(&page).unwrap().contains("private-"));
        let history = load(&dir, session(id), path.clone(), 10).unwrap();
        assert_eq!(history.turns.last().unwrap().items.len(), 1);
        assert!(
            !serde_json::to_string(&history)
                .unwrap()
                .contains("private-")
        );
        let chunk = |version: &str| {
            detail::<TEXT_DETAIL_CHARS>(
                &dir,
                session(id),
                path.clone(),
                &row.cursor,
                version,
                6000,
                &CURSOR_KEY,
            )
        };
        assert!(chunk("wrong").is_err());
        let part = chunk(&row.version).unwrap();
        assert_eq!(part.text, "界".repeat(109));
        assert_eq!(part.activity_output_offset, Some(9));
        assert_eq!(part.next, None);
    }

    #[test]
    fn wrong_or_ambiguous_record_thread_never_enters_full_or_paged_history() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap();
        let id = uuid::Uuid::new_v4();
        let path = fixture(&dir, id);
        for invalid in [json!(uuid::Uuid::new_v4()), json!(false), Value::Null] {
            let mut file = File::create(&path).unwrap();
            write_header(&mut file, id);
            writeln!(
                file,
                "{}",
                json!({"type":"turn_context","payload":{"turn_id":"t"}})
            )
            .unwrap();
            writeln!(file,"{}",json!({"type":"response_item","payload":{"type":"message","role":"user","content":"private","thread_id":id,"threadId":invalid}})).unwrap();
            drop(file);
            assert!(load(&dir, session(id), path.clone(), 10).is_err());
            assert!(page(&dir, session(id), path.clone(), None, 10, &[1; 32]).is_err());
        }
    }

    #[test]
    fn desktop_prompt_and_string_content_have_the_same_history_and_detail_projection() {
        let root = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4();
        let path = fixture(root.path(), id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        let body = "文字".repeat(3400);
        let wrapper = format!(
            "# Files mentioned by the user:\n## file: C:/private/file\r\n## My request:\n{body}"
        );
        for record in [
            json!({"type":"turn_context","payload":{"turn_id":"t"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"developer","content":"hidden"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":wrapper}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"text","text":"ok"},{"type":"localImage","path":"private"}]}}),
        ] {
            writeln!(file, "{record}").unwrap();
        }
        drop(file);
        let root = root.path().canonicalize().unwrap();
        let full = load(&root, session(id), path.clone(), 10).unwrap();
        assert_eq!(full.turns[0].items.len(), 2);
        let page = page(&root, session(id), path.clone(), None, 10, &[1; 32]).unwrap();
        assert_eq!(page.rows.len(), 2);
        assert!(page.rows[1].images.is_empty());
        let row = &page.rows[0];
        assert!(row.truncated && body.starts_with(&row.text));
        let chunk = detail::<TEXT_DETAIL_CHARS>(
            &root,
            session(id),
            path,
            &row.cursor,
            &row.version,
            0,
            &[1; 32],
        )
        .unwrap();
        assert_eq!(chunk.text, "文字".repeat(3000));
        assert_eq!(chunk.next, Some(6000));
        assert_eq!(
            user_display_text("quoted\n# Files pasted by the user:\n## My request:\nx"),
            "quoted\n# Files pasted by the user:\n## My request:\nx"
        );
    }

    #[test]
    fn pages_walk_back_across_turn_and_eight_mib_boundaries_in_order() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(1);
        let path = fixture(root, id);
        write_transcript(&path, id, 120, 95);
        let length = std::fs::metadata(&path).unwrap().len();
        assert!(length > WINDOW);
        let mut file = File::open(&path).unwrap();
        let mut header = String::new();
        let header_end = BufReader::new((&mut file).take(1024 * 1024))
            .read_line(&mut header)
            .unwrap() as u64;
        let window_start = page_window_start(&mut file, length, header_end).unwrap();
        let scan_start = previous_turn_start(&mut file, window_start, header_end)
            .unwrap()
            .unwrap_or(window_start);
        assert!(length - scan_start <= WINDOW * 2);
        let one = read_page(root, &path, id, None, 1);
        assert_eq!(one.rows.len(), 1);

        let mut pages = Vec::new();
        let mut before = None;
        for _ in 0..4 {
            let current = read_page(root, &path, id, before.as_deref(), 20);
            assert_eq!(current.rows.len(), 20);
            assert!(current.has_more);
            before = current.before.clone();
            pages.push(current);
        }
        assert!(pages[3].rows[0].order < WINDOW);
        pages.reverse();
        let rows = pages
            .into_iter()
            .flat_map(|current| current.rows)
            .collect::<Vec<_>>();
        assert!(rows.windows(2).all(|pair| pair[0].order < pair[1].order));
        let ids = rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), rows.len());
        assert_eq!(rows.first().unwrap().id, "user-80");
        assert_eq!(rows.last().unwrap().id, "assistant-119");
    }

    #[test]
    fn empty_bounded_windows_advance_until_older_dialogue_is_reached() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(9);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        append_turn(&mut file, id, 1, "");
        let padding = json!({"type":"fixture_padding","payload":{"data":"x".repeat(90 * 1024)}});
        for _ in 0..110 {
            writeln!(file, "{padding}").unwrap();
        }
        drop(file);

        let first = read_page(root, &path, id, None, 20);
        assert!(first.rows.is_empty());
        assert!(first.has_more);
        let second = read_page(root, &path, id, first.before.as_deref(), 20);
        assert_eq!(
            second
                .rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["user-1", "assistant-1"]
        );
        assert!(!second.has_more);
    }

    #[test]
    fn oversized_unterminated_record_advances_to_older_history() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(10);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        append_turn(&mut file, id, 1, "");
        let oversized = json!({
            "type":"fixture_padding",
            "payload":{"data":"x".repeat(WINDOW as usize + 1_024)}
        });
        write!(file, "{oversized}").unwrap();
        drop(file);

        let first = read_page(root, &path, id, None, 20);
        assert!(first.rows.is_empty());
        assert!(first.has_more);
        assert!(first.before.is_some());
        let second = read_page(root, &path, id, first.before.as_deref(), 20);
        assert_eq!(
            second
                .rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["user-1", "assistant-1"]
        );
        assert!(!second.has_more);
    }

    #[test]
    fn unterminated_final_record_is_read_when_inside_the_bounded_window() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(11);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        writeln!(file, "{}", json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-final","thread_id":id.to_string()}})).unwrap();
        writeln!(file, "{}", json!({"type":"response_item","payload":{"type":"message","id":"user-final","role":"user","content":[{"type":"input_text","text":"question"}]}})).unwrap();
        write!(file, "{}", json!({"type":"response_item","payload":{"type":"message","id":"assistant-final","role":"assistant","content":[{"type":"output_text","text":"answer"}]}})).unwrap();
        drop(file);

        let page = read_page(root, &path, id, None, 20);
        assert_eq!(
            page.rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["user-final", "assistant-final"]
        );
    }

    #[test]
    fn truncated_message_details_are_version_checked_and_chunked() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(8);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        let body = "界".repeat(7_500);
        append_turn(&mut file, id, 1, &body);
        drop(file);

        let page = read_page(root, &path, id, None, 1);
        let row = page.rows.last().unwrap();
        assert!(row.truncated);
        let first = detail::<TEXT_DETAIL_CHARS>(
            root,
            session(id),
            path.clone(),
            &row.cursor,
            &row.version,
            0,
            &CURSOR_KEY,
        )
        .unwrap();
        assert_eq!(first.key, row.key);
        let next = first.next.unwrap();
        let second = detail::<TEXT_DETAIL_CHARS>(
            root,
            session(id),
            path.clone(),
            &row.cursor,
            &row.version,
            next,
            &CURSOR_KEY,
        )
        .unwrap();
        assert_eq!(first.text + &second.text, format!("answer-1{body}"));
        assert!(
            detail::<TEXT_DETAIL_CHARS>(
                root,
                session(id),
                path,
                &row.cursor,
                "stale-version",
                0,
                &CURSOR_KEY,
            )
            .is_err()
        );
    }

    #[test]
    fn reasoning_summary_is_projected_as_activity_without_raw_content() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(10);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-reasoning","thread_id":id.to_string()}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"reasoning","id":"reasoning-1","summary":[{"type":"summary_text","text":"Visible summary"},{"type":"other","text":"ignored"},{"type":"summary_text","text":"continued"}],"content":[{"type":"output_text","text":"raw reasoning must not leak"}],"metadata":{"secret":"private"}}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"message","id":"assistant-1","role":"assistant","content":[{"type":"output_text","text":"answer"}]}})
        )
        .unwrap();
        drop(file);

        let page = read_page(root, &path, id, None, 10);
        assert_eq!(page.rows.len(), 2);
        let reasoning = &page.rows[0];
        assert!(matches!(reasoning.role, HistoryRole::Activity));
        assert_eq!(reasoning.text, "Visible summary\ncontinued");
        assert!(!reasoning.truncated);
        assert!(
            !serde_json::to_string(reasoning)
                .unwrap()
                .contains("raw reasoning must not leak")
        );
        assert!(matches!(page.rows[1].role, HistoryRole::Assistant));
    }

    #[test]
    fn full_history_projects_reasoning_summary_without_raw_content() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(11);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-full","thread_id":id.to_string()}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"reasoning","id":"reasoning-full","summary":[{"type":"summary_text","text":"Visible summary"},{"type":"summary_text","text":"continued"}],"content":[{"type":"output_text","text":"raw full reasoning must not leak"}],"metadata":{"secret":"private"}}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"message","id":"assistant-full","role":"assistant","content":[{"type":"output_text","text":"answer"}]}})
        )
        .unwrap();
        drop(file);

        let history = load(root, session(id), path, 10).unwrap();
        assert_eq!(history.turns.len(), 1);
        assert!(matches!(
            history.turns[0].items[0],
            Message::ReasoningMessage { .. }
        ));
        let reasoning = &history.turns[0].items[0];
        let Message::ReasoningMessage { text, .. } = reasoning else {
            unreachable!();
        };
        assert_eq!(text, "Visible summary\ncontinued");
        assert!(
            !serde_json::to_string(reasoning)
                .unwrap()
                .contains("raw full reasoning must not leak")
        );
        assert!(matches!(
            history.turns[0].items[1],
            Message::AgentMessage { .. }
        ));
    }

    #[test]
    fn tool_and_file_activity_history_is_typed_bounded_and_detailable() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(12);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-tools","thread_id":id.to_string()}})
        )
        .unwrap();
        let command = format!("echo {}", "x".repeat(ACTIVITY_PREVIEW_CHARS + 100));
        let output = format!("result {}", "y".repeat(ACTIVITY_PREVIEW_CHARS + 100));
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"commandExecution","id":"command-1","command":command,"aggregatedOutput":output,"exitCode":7,"status":"completed","commandActions":[{"type":"read","command":"do not expose"}],"metadata":{"secret":"do not expose"}}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"fileChange","id":"patch-1","status":"completed","changes":[{"path":"src/main.rs","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-old\n+new\n"},{"path":"new.txt","kind":{"type":"add"},"diff":"one\ntwo"}],"metadata":{"secret":"do not expose"}}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{"type":"message","id":"assistant-1","role":"assistant","content":[{"type":"output_text","text":"done"}]}})
        )
        .unwrap();
        drop(file);

        let page = read_page(root, &path, id, None, 10);
        assert_eq!(page.rows.len(), 3);
        let command_row = &page.rows[0];
        let command_activity = command_row.activity.as_ref().unwrap();
        assert_eq!(command_activity.kind, "commandExecution");
        assert_eq!(command_activity.exit_code, Some(7));
        assert_eq!(
            command_activity.command_actions[0].action_type.as_deref(),
            Some("read")
        );
        assert!(command_row.truncated);
        let command_detail = detail::<TEXT_DETAIL_CHARS>(
            root,
            session(id),
            path.clone(),
            &command_row.cursor,
            &command_row.version,
            0,
            &CURSOR_KEY,
        )
        .unwrap();
        assert!(!command_detail.text.contains("do not expose"));
        assert_eq!(
            command_detail.activity_output_offset,
            Some(command.chars().count() + 2)
        );
        let file_activity = page.rows[1].activity.as_ref().unwrap();
        assert_eq!(file_activity.kind, "fileChange");
        assert_eq!(file_activity.activity_type.as_deref(), Some("file-diff"));
        assert_eq!(file_activity.activity_files[0].path, "src/main.rs");
        assert_eq!(
            (
                file_activity.activity_files[0].added,
                file_activity.activity_files[0].removed
            ),
            (1, 1)
        );
        assert_eq!(file_activity.activity_files[1].path, "new.txt");
        assert_eq!(
            (
                file_activity.activity_files[1].added,
                file_activity.activity_files[1].removed
            ),
            (2, 0)
        );
        let history = load(root, session(id), path, 10).unwrap();
        assert!(matches!(
            history.turns[0].items[0],
            Message::ActivityMessage { .. }
        ));
        let serialized = serde_json::to_string(&history).unwrap();
        assert!(!serialized.contains("metadata"));
        assert!(!serialized.contains("do not expose"));
    }

    #[test]
    fn row_and_page_budgets_are_enforced() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(2);
        let path = fixture(root, id);
        let mut file = File::create(&path).unwrap();
        write_header(&mut file, id);
        let text = "x".repeat(6_000);
        for number in 0..40 {
            append_turn(&mut file, id, number, &text);
        }
        drop(file);
        let page = read_page(root, &path, id, None, 200);
        assert!(page.rows.len() <= 100);
        assert!(serde_json::to_vec(&page.rows).unwrap().len() <= PAGE_BYTES);
        assert!(page.has_more);
        assert!(page.before.is_some());
    }

    #[test]
    fn cursor_tampering_and_wrong_thread_reset_to_latest_page() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let first_id = uuid::Uuid::from_u128(3);
        let first_path = fixture(root, first_id);
        write_transcript(&first_path, first_id, 4, 0);
        let first = read_page(root, &first_path, first_id, None, 2);
        let mut token = first.before.clone().unwrap();
        let replacement = if token.ends_with('0') { '1' } else { '0' };
        token.pop();
        token.push(replacement);
        assert!(read_page(root, &first_path, first_id, Some(&token), 2).reset);

        let second_id = uuid::Uuid::from_u128(4);
        let second_path = fixture(root, second_id);
        write_transcript(&second_path, second_id, 4, 0);
        let wrong_thread = read_page(root, &second_path, second_id, first.before.as_deref(), 2);
        assert!(wrong_thread.reset);
        assert_eq!(wrong_thread.rows.last().unwrap().id, "assistant-3");

        let initial = read_page(root, &second_path, second_id, None, 10);
        assert_eq!(
            initial
                .rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            [
                "user-0",
                "assistant-0",
                "user-1",
                "assistant-1",
                "user-2",
                "assistant-2",
                "user-3",
                "assistant-3"
            ]
        );
        let legacy = format!("{}.{}", initial.epoch, initial.rows[5].key);
        let legacy_page = read_page(root, &second_path, second_id, Some(&legacy), 2);
        assert!(!legacy_page.reset);
        assert_eq!(
            legacy_page
                .rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["assistant-1", "user-2"]
        );

        let mut restarted_key = [0; 32];
        restarted_key[0] = 1;
        assert!(
            page(
                root,
                session(first_id),
                first_path,
                first.before.as_deref(),
                2,
                &restarted_key,
            )
            .unwrap()
            .reset
        );
    }

    #[test]
    fn append_truncate_and_same_size_replace_invalidate_cursors() {
        for mutation in ["append", "truncate", "replace"] {
            let temporary = TempDir::new().unwrap();
            let root_path = temporary.path().canonicalize().unwrap();
            let root = root_path.as_path();
            let id = uuid::Uuid::from_u128(5);
            let path = fixture(root, id);
            write_transcript(&path, id, 5, 0);
            let first = read_page(root, &path, id, None, 2);
            let token = first.before.unwrap();
            let original_length = std::fs::metadata(&path).unwrap().len();
            match mutation {
                "append" => {
                    let mut file = std::fs::OpenOptions::new()
                        .append(true)
                        .open(&path)
                        .unwrap();
                    writeln!(file, "{{\"type\":\"fixture_padding\"}}").unwrap();
                }
                "truncate" => {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(&path)
                        .unwrap()
                        .set_len(original_length - 1)
                        .unwrap();
                }
                "replace" => {
                    let contents = std::fs::read_to_string(&path).unwrap();
                    let replaced = contents.replace("answer-4", "answer-X");
                    std::fs::write(&path, replaced).unwrap();
                    assert_eq!(std::fs::metadata(&path).unwrap().len(), original_length);
                }
                _ => unreachable!(),
            }
            assert!(
                read_page(root, &path, id, Some(&token), 2).reset,
                "{mutation}"
            );
        }
    }

    #[test]
    fn rollout_header_and_canonical_path_are_required() {
        let temporary = TempDir::new().unwrap();
        let root_path = temporary.path().canonicalize().unwrap();
        let root = root_path.as_path();
        let id = uuid::Uuid::from_u128(6);
        let path = fixture(root, id);
        write_transcript(&path, uuid::Uuid::from_u128(7), 1, 0);
        assert!(page(root, session(id), path.clone(), None, 20, &CURSOR_KEY).is_err());

        let outside = root.join("outside.jsonl");
        write_transcript(&outside, id, 1, 0);
        assert!(page(root, session(id), outside, None, 20, &CURSOR_KEY).is_err());
    }
}
