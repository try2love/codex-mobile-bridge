use super::{INVALID, ImageSource};
use anyhow::{Result, ensure};
use bridge_domain::recorded_edit::{EditEvidence, RecordedEdit, valid_path};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
struct Turn {
    status: Option<&'static str>,
    started: Option<Value>,
    ended: Option<Value>,
    last_answer: Option<usize>,
    completed_answer: Option<(usize, u64)>,
}

fn clock(event: &Value) -> Option<Value> {
    event
        .get("time")
        .filter(|v| v.is_number() || v.as_str().is_some_and(|s| s.len() <= 64))
        .cloned()
}

fn ending(reason: &Value) -> Option<&'static str> {
    match reason["kind"].as_str()? {
        "completed" => Some("completed"),
        "aborted" | "interrupted" => Some("interrupted"),
        "blocked" | "error" | "max-tokens" | "forked" => Some("failed"),
        _ => None,
    }
}

fn intact(record: &Value) -> bool {
    record.is_object()
        && record["error"].is_null()
        && record.get("success").is_none_or(|v| v == true)
        && ["truncated", "isError", "is_error", "cut_for_size"]
            .iter()
            .all(|field| record.get(field).is_none_or(|v| v == false))
}

fn edit_evidence(kind: &str, data: &Value) -> Option<EditEvidence> {
    let call_id = |value: &Value| {
        value
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .map(str::to_owned)
    };
    if kind == "tool/call" {
        let name = data["name"].as_str()?;
        if !matches!(
            name,
            "edit" | "write" | "apply_patch" | "str_replace_editor"
        ) || !intact(data)
        {
            return None;
        }
        let path = if matches!(name, "edit" | "write") {
            let args: Value = serde_json::from_str(data["arguments"].as_str()?).ok()?;
            Some(
                args["file_path"]
                    .as_str()
                    .filter(|s| valid_path(s))?
                    .to_owned(),
            )
        } else {
            None
        };
        return Some(EditEvidence::Call {
            id: call_id(&data["callId"])?,
            path,
        });
    }
    let message = &data["message"];
    let source = &message["source"];
    let meta = &data["meta"];
    if kind != "tool/result"
        || source["kind"] != "tool"
        || message["isError"] != false
        || ![data, message, meta].into_iter().all(intact)
    {
        return None;
    }
    let diffs = meta["diffs"].as_array()?;
    if diffs.is_empty() || diffs.len() > 128 {
        return None;
    }
    let edits = diffs
        .iter()
        .filter_map(|diff| {
            if !intact(diff) || diff.get("status").is_some_and(|s| s != "completed") {
                return None;
            }
            let old = match diff.get("oldText")? {
                Value::Null => "",
                value => value.as_str()?,
            };
            RecordedEdit::replacement(
                diff["path"].as_str()?,
                old,
                diff["newText"].as_str()?,
                false,
            )
        })
        .collect();
    Some(EditEvidence::Result {
        id: call_id(&source["callId"])?,
        edits,
    })
}

pub(super) fn messages(
    edits: &mut HashMap<String, EditEvidence>,
    records: &[Value],
    endpoint: uuid::Uuid,
    mut image: impl FnMut(ImageSource) -> String,
    fork_point: impl Fn(u64) -> Result<Option<String>>,
) -> Result<Vec<Value>> {
    let mut turns = HashMap::<String, Turn>::new();
    let mut result = Vec::new();
    // A native page can start in the middle of a turn. A following explicit
    // message/end can identify its prefix, but a new start cannot.
    let mut current = records
        .iter()
        .map(|r| &r["event"])
        .take_while(|event| event["type"] != "turn/start")
        .find_map(|event| event["data"]["turn"].as_u64());
    for record in records {
        let event = &record["event"];
        let data = &event["data"];
        let kind = event["type"].as_str().unwrap_or_default();
        let seq = event["seq"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!(INVALID))?;
        let explicit = data["turn"].as_u64();
        current = explicit.or(current);
        let turn_id = current.map_or_else(|| format!("event-{seq}"), |n| n.to_string());
        let turn = turns.entry(turn_id.clone()).or_default();
        let first = result.len();
        match kind {
            "turn/start" if explicit.is_some() => {
                turn.status = Some("inProgress");
                turn.started = clock(event);
                turn.last_answer = None;
                turn.completed_answer = None;
            }
            "turn/end" if explicit.is_some() => {
                turn.status = ending(&data["reason"]);
                turn.ended = clock(event);
                turn.completed_answer = turn.last_answer.map(|answer| (answer, seq));
                current = None;
            }
            "user/message" | "assistant/message" => {
                append_message(
                    &mut result,
                    event,
                    seq,
                    kind == "user/message",
                    endpoint,
                    &mut image,
                )?;
            }
            "tool/call" | "tool/result" | "todo/write" => {
                if let Some(edit) = edit_evidence(kind, data) {
                    edits.insert(seq.to_string(), edit);
                    // Keep the proposed arguments and the full receipt out of the activity text.
                    result.push(
                        json!({"id":seq.to_string(),"role":"activity","kind":"fileChange",
                        "title":"编辑文件","text":"","attachments":[]}),
                    );
                } else {
                    result.push(activity(seq, kind, data));
                }
            }
            _ => continue,
        }
        for (offset, row) in result[first..].iter_mut().enumerate() {
            row["key"] = row["id"].clone();
            row["turnId"] = json!(turn_id);
            row["truncated"] = json!(false);
            if row["role"] == "assistant" {
                turn.last_answer = Some(first + offset);
            }
        }
        ensure!(result.len() <= 50000, INVALID);
    }
    for (index, row) in result.iter_mut().enumerate() {
        let turn = &turns[row["turnId"].as_str().unwrap()];
        if let Some(status) = turn.status {
            row["turnStatus"] = json!(status);
            if row["role"] == "assistant" {
                row["phase"] = json!("commentary");
                if status == "completed"
                    && let Some((answer, seq)) = turn.completed_answer
                    && answer == index
                {
                    row["phase"] = json!("final_answer");
                    if let Some(point) = fork_point(seq)? {
                        row["forkMessageId"] = json!(point);
                    }
                }
            }
        }
        if let Some(time) = &turn.started {
            row["turnStartedAt"] = time.clone();
        }
        if let Some(time) = &turn.ended {
            row["turnCompletedAt"] = time.clone();
        }
    }
    Ok(result)
}

fn append_message(
    rows: &mut Vec<Value>,
    event: &Value,
    seq: u64,
    user: bool,
    endpoint: uuid::Uuid,
    image: &mut impl FnMut(ImageSource) -> String,
) -> Result<()> {
    let data = &event["data"];
    let message = data.get("message").unwrap_or(data);
    let source = &message["source"];
    let context = user
        && source["kind"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != "user");
    let content = &message["content"];
    let parts = content
        .as_array()
        .map_or(std::slice::from_ref(content), Vec::as_slice);
    ensure!(parts.len() <= 4096, INVALID);
    let mut timestamp = clock(event);
    for (part, block) in parts.iter().enumerate() {
        let mut row = json!({"id":format!("{seq}:{part}"),"attachments":[],"text":""});
        if block["type"] == "image" {
            let name = block["attachment"]["name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 512)
                .unwrap_or("图片");
            row["attachments"] = json!([{"type":"image","name":name,"desktopId":image(ImageSource{seq,part,endpoint})}]);
        } else {
            let Some(text) = block
                .as_str()
                .or_else(|| block["text"].as_str())
                .or_else(|| block["thinking"].as_str())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            row["text"] = json!(text);
        }
        let (role, kind) = if context {
            row["title"] = json!("上下文");
            row["activityType"] = json!("context");
            ("activity", "context")
        } else if matches!(block["type"].as_str(), Some("thinking" | "reasoning")) {
            ("reasoning", "reasoning")
        } else if user {
            ("user", "userMessage")
        } else {
            ("assistant", "agentMessage")
        };
        row["role"] = json!(role);
        row["kind"] = json!(kind);
        if matches!(role, "user" | "assistant")
            && let Some(time) = timestamp.take()
        {
            row["timestamp"] = time;
        }
        if !user
            && let (Some(provider), Some(model)) =
                (source["provider"].as_str(), source["model"].as_str())
            && !model.is_empty()
            && model.len() + provider.len() <= 512
        {
            row["model"] = json!(if provider.is_empty() {
                model.to_owned()
            } else {
                format!("{provider}/{model}")
            });
            let selected = &data["modelSelection"];
            if selected["provider"] == provider
                && selected["model"] == model
                && let Some(effort) = selected["reasoningEffort"]
                    .as_str()
                    .filter(|s| s.len() <= 128)
            {
                row["effort"] = json!(effort);
            }
        }
        rows.push(row);
    }
    Ok(())
}

fn activity(seq: u64, kind: &str, data: &Value) -> Value {
    let tool = data["name"]
        .as_str()
        .or_else(|| data["toolName"].as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(160).collect::<String>());
    let mut display = json!({});
    for field in [
        "name",
        "toolName",
        "input",
        "args",
        "arguments",
        "text",
        "content",
        "output",
        "result",
        "error",
        "todos",
        "items",
    ] {
        if let Some(value) = data.get(field) {
            display[field] = value.clone();
        }
    }
    let text = serde_json::to_string_pretty(&display).unwrap();
    let mut row = json!({"id":seq.to_string(),"role":"activity","kind":kind,
        "title":tool.as_deref().unwrap_or(kind),"text":text,"attachments":[]});
    if kind == "tool/result" && tool.is_none() {
        row["activityType"] = json!("tool-output");
    }
    if kind == "todo/write" {
        row["activityType"] = json!("plan");
    } else {
        let offset = if kind == "tool/call" {
            text.chars().count()
        } else {
            0
        };
        row["activityInputLength"] = json!(offset);
        row["activityOutputOffset"] = json!(offset);
    }
    if let Some(name) = tool {
        row["toolName"] = json!(name);
    }
    row
}
