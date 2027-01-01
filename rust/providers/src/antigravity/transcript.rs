use super::{Page, Session, checked_bytes, local_path, present, timestamp};
use anyhow::{Context, Result, ensure};
use bridge_domain::recorded_edit::{EditEvidence, RecordedEdit};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
};

const MAX_LOG_BYTES: usize = 32 * 1024 * 1024;

pub(super) fn path(cid: &str) -> String {
    format!("brain/{cid}/.system_generated/logs/transcript.jsonl")
}

pub(super) fn user_text(raw: &str) -> String {
    if let Some((_, body)) = raw.split_once("<USER_REQUEST>") {
        return body
            .split_once("</USER_REQUEST>")
            .map_or(String::new(), |(text, _)| text.trim().into());
    }
    let mut text = raw.to_owned();
    for name in [
        "ADDITIONAL_METADATA",
        "USER_SETTINGS_CHANGE",
        "EPHEMERAL_MESSAGE",
    ] {
        let start = format!("<{name}>");
        let end = format!("</{name}>");
        while let Some(i) = text.find(&start) {
            let Some(j) = text[i..].find(&end) else {
                text.truncate(i);
                break;
            };
            text.replace_range(i..i + j + end.len(), "");
        }
    }
    text.trim().to_owned()
}

#[derive(Deserialize)]
struct Step {
    step_index: Option<u64>,
    #[serde(rename = "type")]
    kind: Option<String>,
    content: Option<Value>,
    created_at: Option<Value>,
    tool_calls: Option<Vec<Value>>,
    model: Option<Value>,
    effort: Option<Value>,
    status: Option<String>,
    media: Option<Vec<Value>>,
    truncated_fields: Option<Vec<String>>,
}

#[derive(Clone)]
pub struct ImageSource {
    step: u64,
    part: usize,
}

struct Image {
    id: String,
    path: PathBuf,
    mime: String,
}

impl ImageSource {
    fn resolve(&self, session: &Session, step: &Step) -> Option<Image> {
        let media = step.media.as_ref()?.get(self.part)?;
        let mime = media["mime_type"].as_str()?;
        if !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        ) {
            return None;
        }
        let uri = media["uri"].as_str().filter(|s| s.len() <= 32768)?;
        let path = local_path(uri)?;
        session.image_root(&path, true)?;
        let owner = (&session.summary["id"], &session.summary["cwd"]);
        let key = serde_json::to_vec(&(
            owner,
            self.step,
            self.part,
            &step.kind,
            &step.created_at,
            uri,
            mime,
        ))
        .ok()?;
        Some(Image {
            id: hex::encode(Sha256::digest(key)),
            path,
            mime: mime.to_owned(),
        })
    }
}

fn attachments(
    session: &Session,
    index: u64,
    step: &Step,
    sources: &mut HashMap<String, ImageSource>,
) -> Result<Vec<Value>> {
    let mut result = vec![];
    let count = step.media.as_ref().map_or(0, Vec::len);
    ensure!(count <= 4096, "Antigravity 媒体数量超过限制");
    for part in 0..count {
        let source = ImageSource { step: index, part };
        let Some(image) = source.resolve(session, step) else {
            continue;
        };
        let name = image
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| name.len() <= 512)
            .unwrap_or("图片");
        result.push(json!({"type":"image","kind":"image","name":name,"desktopId":image.id}));
        sources.insert(image.id, source);
        ensure!(sources.len() <= 50000, "Antigravity 图片数量超过限制");
    }
    Ok(result)
}

fn row(index: u64, turn: u64, tag: &str, role: &str, text: &str, ts: Option<i64>) -> Value {
    let key = format!("step-{index}-{tag}");
    let kind = match role {
        "user" => "userMessage",
        "assistant" => "agentMessage",
        _ => "commandExecution",
    };
    json!({"key":key,"id":key,"role":role,"kind":kind,"turnId":format!("turn-{turn}"),
        "turnStatus":"completed","timestamp":ts,"text":text,"attachments":[],"truncated":false})
}

fn reconcile(bytes: &[u8]) -> Result<Vec<(u64, Step)>> {
    // Native revert/fork appends a replacement suffix. Every step, including
    // invisible ones, participates before filtering or slicing by page.
    let mut steps = Vec::new();
    for (line, raw) in bytes.split(|b| *b == b'\n').enumerate() {
        if raw.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        ensure!(
            raw.len() <= 4 * 1024 * 1024 && line < 100_000,
            "Antigravity 步骤超过限制"
        );
        let step: Step = serde_json::from_slice(raw)?;
        let index = step.step_index.unwrap_or(line as u64);
        while steps.last().is_some_and(|(previous, _)| *previous >= index) {
            steps.pop();
        }
        steps.push((index, step));
    }
    Ok(steps)
}

struct Transcript {
    steps: Vec<(u64, Step)>,
    revision: String,
}

fn read(session: &Session) -> Result<Transcript> {
    let relative = path(&session.cid);
    let bytes = checked_bytes(&session.root, &relative, MAX_LOG_BYTES)?;
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&session.summary)?);
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(&bytes);
    let mut steps = reconcile(&bytes)?;
    let truncated = |step: &Step| {
        step.truncated_fields
            .as_ref()
            .is_some_and(|fields| !fields.is_empty())
    };
    if steps.iter().any(|(_, s)| truncated(s)) {
        let full = relative.replace("transcript.jsonl", "transcript_full.jsonl");
        if present(&session.root.join(&full), false)? {
            let bytes = checked_bytes(&session.root, &full, MAX_LOG_BYTES - bytes.len())?;
            hash.update(&bytes);
            // Both logs can contain abandoned branches. Only hydrate a step
            // which is still present in both current sequences.
            let mut complete = reconcile(&bytes)?.into_iter().collect::<HashMap<_, _>>();
            for (index, step) in &mut steps {
                if truncated(step)
                    && let Some(full) = complete.remove(index)
                    && step.kind == full.kind
                    && step.created_at == full.created_at
                {
                    *step = full;
                }
            }
        }
    }
    Ok(Transcript {
        steps,
        revision: hex::encode(hash.finalize()),
    })
}

pub(super) fn image(
    session: &Session,
    reference: &str,
    source: &ImageSource,
) -> Result<(PathBuf, String)> {
    let (_, step) = read(session)?
        .steps
        .into_iter()
        .find(|(i, _)| *i == source.step)
        .context("图片步骤已失效")?;
    let image = source
        .resolve(session, &step)
        .filter(|image| image.id == reference)
        .context("图片引用已变化")?;
    Ok((image.path, image.mime))
}

fn applied_edit(call: &Value, name: &str) -> Option<RecordedEdit> {
    let args = &call["args"];
    if call["status"] != "DONE"
        || call
            .get("error_message")
            .is_some_and(|m| !m.is_null() && m != "")
        || !args.is_object()
        || [call, args].iter().any(|row| {
            !row["error"].is_null()
                || row["truncated"] == true
                || row["success"] == false
                || row["isError"] == true
                || row["is_error"] == true
        })
    {
        return None;
    }
    let (path, old, new) = match name {
        "edit_file" if args.get("TargetFile").is_none() => ("Path", "Target", "Replacement"),
        "replace_file_content" if args.get("Path").is_none() => {
            ("TargetFile", "TargetContent", "ReplacementContent")
        }
        "write_file" if args.get("TargetFile").is_none() => ("Path", "OldContent", "Content"),
        "write_to_file" if args.get("Path").is_none() => {
            ("TargetFile", "OldContent", "CodeContent")
        }
        _ => return None,
    };
    let whole = old == "OldContent";
    let before = if whole && args["IsNewFile"] == true {
        ""
    } else {
        args[old].as_str()?
    };
    RecordedEdit::replacement(args[path].as_str()?, before, args[new].as_str()?, whole)
}

fn messages(
    session: &Session,
    steps: Vec<(u64, Step)>,
    sources: &mut HashMap<String, ImageSource>,
    edits: &mut HashMap<String, EditEvidence>,
) -> Result<Vec<Value>> {
    let mut turn = steps.first().map_or(0, |(i, _)| *i);
    let mut result: Vec<Value> = vec![];
    let mut pending: VecDeque<usize> = VecDeque::new();
    for (i, step) in steps {
        let text = step
            .content
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let ts = step.created_at.as_ref().and_then(|t| {
            if let Some(s) = t.as_str() {
                timestamp(s)
            } else {
                timestamp(&t.to_string())
            }
        });
        match step.kind.as_deref().unwrap_or_default() {
            "USER_INPUT" => {
                pending.clear();
                turn = i;
                let prompt = user_text(text);
                let media = attachments(session, i, &step, sources)?;
                if !prompt.is_empty() || !media.is_empty() {
                    let mut message = row(i, turn, "user", "user", &prompt, ts);
                    message["attachments"] = Value::Array(media);
                    result.push(message);
                }
            }
            "PLANNER_RESPONSE" => {
                pending.clear();
                let media = attachments(session, i, &step, sources)?;
                for (n, call) in step.tool_calls.unwrap_or_default().iter().enumerate() {
                    let Some(name) = call["name"]
                        .as_str()
                        .filter(|name| !name.is_empty() && name.len() <= 160)
                    else {
                        continue;
                    };
                    let mut tool = row(i, turn, &format!("tool-{n}"), "activity", name, ts);
                    tool["title"] = json!(name);
                    tool["toolName"] = json!(name);
                    tool["activityInputLength"] = json!(name.chars().count());
                    tool["activityOutputOffset"] = tool["activityInputLength"].clone();
                    if step.truncated_fields.as_ref().is_none_or(Vec::is_empty)
                        && !matches!(step.status.as_deref(), Some("ERROR" | "FAILED"))
                        && let Some(applied) = applied_edit(call, name)
                    {
                        edits.insert(
                            format!("step-{i}-tool-{n}"),
                            EditEvidence::Applied(vec![applied]),
                        );
                    }
                    pending.push_back(result.len());
                    result.push(tool);
                    ensure!(result.len() <= 50_000, "Antigravity 工具步骤超过限制");
                }
                if !text.is_empty() || !media.is_empty() {
                    let mut reply = row(i, turn, "assistant", "assistant", text, ts);
                    reply["attachments"] = Value::Array(media);
                    if pending.is_empty() {
                        reply["phase"] = json!("final_answer");
                    } else {
                        reply["phase"] = json!("commentary");
                    }
                    if matches!(step.status.as_deref(), Some("ERROR" | "FAILED")) {
                        reply["turnStatus"] = json!("failed");
                    }
                    for (field, value) in [("model", step.model), ("effort", step.effort)] {
                        if let Some(Value::String(label)) = value
                            && label.len() <= 256
                            && !label.chars().any(char::is_control)
                        {
                            reply[field] = json!(label);
                        }
                    }
                    result.push(reply);
                }
            }
            "TOOL_RESPONSE" | "GENERIC" => {
                let target = pending.pop_front();
                let media = attachments(session, i, &step, sources)?;
                if text.is_empty() && media.is_empty() {
                    continue;
                }
                if let Some(n) = target {
                    let tool = &mut result[n];
                    tool["attachments"] = Value::Array(media);
                    if text.is_empty() {
                        continue;
                    }
                    let input = tool["text"].as_str().unwrap_or_default();
                    tool["text"] = json!(format!("{input}\n\n{text}"));
                    tool["activityOutputOffset"] =
                        json!(tool["activityInputLength"].as_u64().unwrap() + 2);
                } else {
                    let mut output = row(i, turn, "output", "activity", text, ts);
                    output["attachments"] = Value::Array(media);
                    output["title"] = json!("工具输出");
                    output["activityInputLength"] = json!(0);
                    output["activityOutputOffset"] = json!(0);
                    result.push(output);
                }
            }
            _ => {}
        }
        ensure!(result.len() <= 50_000, "Antigravity 消息超过限制");
    }
    Ok(result)
}

pub(super) fn task_entries(session: &Session) -> Result<(Vec<Value>, bool)> {
    let transcript = read(session)?;
    let rows = messages(
        session,
        transcript.steps,
        &mut HashMap::new(),
        &mut HashMap::new(),
    )?;
    let mut entries = Vec::new();
    let mut remaining = 64 * 1024;
    let mut truncated = false;
    for row in rows.into_iter().rev() {
        if entries.len() >= 256 || remaining == 0 {
            truncated = true;
            break;
        }
        let text = row["text"].as_str().unwrap_or_default();
        let start = text.ceil_char_boundary(text.len().saturating_sub(remaining));
        truncated |= start > 0;
        remaining -= text.len() - start;
        entries.push(
            json!({"id":row["id"],"role":row["role"],"text":&text[start..],
            "title":row["title"],"timestamp":row["timestamp"]}),
        );
    }
    entries.reverse();
    Ok((entries, truncated))
}

pub(super) fn page(session: Session, before: Option<&str>, limit: usize) -> Result<Page> {
    ensure!((1..=100).contains(&limit), "历史页大小无效");
    let Transcript { steps, revision } = read(&session)?;
    // Line numbers preserve old histories, but only native indices identify a turn.
    let last_step = steps.last().and_then(|(_, step)| step.step_index);
    let last_input = steps
        .iter()
        .rev()
        .find(|(_, step)| step.kind.as_deref() == Some("USER_INPUT"))
        .and_then(|(_, step)| step.step_index);
    let mut sources = HashMap::new();
    let mut edits = HashMap::new();
    let mut messages = messages(&session, steps, &mut sources, &mut edits)?;
    if let Some(cursor) = before {
        let (epoch, offset) = cursor.split_once('.').context("历史游标无效")?;
        let end = offset.parse::<usize>()?;
        ensure!(
            epoch == revision && end > 0 && end < messages.len(),
            "Antigravity 历史已变化"
        );
        messages.truncate(end);
    }
    let start = messages.len().saturating_sub(limit);
    let before = (start > 0).then(|| format!("{revision}.{start}"));
    let mut messages = messages.split_off(start);
    let completion = super::clock::annotate(&session.summary, last_input, last_step, &mut messages);
    let images = messages
        .iter()
        .flat_map(|row| row["attachments"].as_array().unwrap())
        .filter_map(|item| {
            let id = item["desktopId"].as_str()?;
            sources.remove_entry(id)
        })
        .collect();
    Ok(Page {
        session: session.summary,
        messages,
        images,
        edits,
        revision,
        before,
        completion,
    })
}
