//! Pair outputs with their in-turn call and bind native events to the same turn.
use super::{MAX_RECORD_LINE_BYTES, WINDOW, check_thread, page_window_start, read_line_bounded};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
};
use uuid::Uuid;

const MAX_CALLS: usize = 256;
const MAX_COMMAND_BYTES: usize = 16 * 1024;

enum Call {
    Command(String),
    Tool { name: String, custom: bool },
}

pub(super) struct TurnItems {
    thread: Uuid,
    turn: Option<String>,
    // A second call with the same ID invalidates the pair, including non-shell calls.
    pending: HashMap<String, Option<Call>>,
}

impl TurnItems {
    pub(super) fn new(thread: Uuid) -> Self {
        Self {
            thread,
            turn: None,
            pending: HashMap::new(),
        }
    }
    pub(super) fn observe(&mut self, record: &Value) -> Option<Value> {
        let payload = &record["payload"];
        let kind = payload["type"].as_str();
        let started = record["type"] == "event_msg" && kind == Some("task_started");
        if started || record["type"] == "turn_context" {
            let turn = payload["turn_id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control));
            if started || self.turn.as_deref() != turn {
                self.pending.clear();
                self.turn = turn.map(str::to_owned);
            }
            return None;
        }
        let turn = self.turn.as_deref()?;
        if record["type"] == "event_msg" && matches!(kind, Some("task_complete" | "turn_aborted")) {
            self.pending.clear();
            self.turn = None;
            return None;
        }
        if record["type"] == "event_msg" && kind == Some("item_completed") {
            let item = &payload["item"];
            if payload.get("turn_id").is_some_and(|id| id != turn)
                || check_thread(item, self.thread).is_err()
                || item.get("turn_id").is_some_and(|id| id != turn)
            {
                return None;
            }
            if matches!(item["type"].as_str(), Some("fileChange" | "FileChange")) {
                let mut file = item.clone();
                if file.get("status").is_none() {
                    file["status"] = json!("completed");
                }
                return Some(file);
            }
            let thread = Uuid::parse_str(payload["thread_id"].as_str()?).ok()?;
            if thread != self.thread || payload["turn_id"] != turn {
                return None;
            }
            let projected = match item["type"].as_str()? {
                "ImageView" | "imageView" => json!({"type":"ImageView", "path":item["path"]}),
                "Extension" if item["kind"] == "image_gen.generation" => {
                    json!({"type":"imageGeneration", "status":item["status"], "result":item["result"]})
                }
                _ => return None,
            };
            return (!super::images::parts(&projected).is_empty()).then_some(projected);
        }
        if record["type"] != "response_item" || payload.get("turn_id").is_some_and(|id| id != turn)
        {
            return None;
        }
        let id = payload["call_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 512)?;
        match kind? {
            "function_call" | "custom_tool_call" => {
                if let Some(existing) = self.pending.get_mut(id) {
                    *existing = None;
                } else if self.pending.len() < MAX_CALLS {
                    self.pending.insert(id.to_owned(), call(payload));
                }
                None
            }
            "function_call_output" | "custom_tool_call_output" => {
                let custom = kind == Some("custom_tool_call_output");
                let output = &payload["output"];
                match self.pending.remove(id)?? {
                    Call::Command(command) if !custom => Some(
                        json!({"type":"commandExecution", "command":command, "aggregatedOutput":output.as_str()?}),
                    ),
                    Call::Tool {
                        name,
                        custom: expected,
                    } if custom == expected => {
                        let result = match output {
                            Value::String(raw) => serde_json::from_str(raw).ok()?,
                            _ => output.clone(),
                        };
                        let mut tool =
                            json!({"type":"dynamicToolCall", "tool":name, "status":"completed"});
                        tool["result"] = result;
                        (!super::images::parts(&tool).is_empty()).then_some(tool)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

fn call(payload: &Value) -> Option<Call> {
    let name = payload["name"].as_str()?;
    let custom = payload["type"] == "custom_tool_call";
    let field = match (custom, name) {
        (false, "shell_command") => "command",
        (false, "exec_command") => "cmd",
        _ => {
            return (!name.trim().is_empty()
                && name.len() <= 160
                && !name.chars().any(char::is_control))
            .then(|| Call::Tool {
                name: name.into(),
                custom,
            });
        }
    };
    let args: Value = serde_json::from_str(payload["arguments"].as_str()?).ok()?;
    let command = args[field].as_str()?;
    (!command.trim().is_empty() && command.len() <= MAX_COMMAND_BYTES)
        .then(|| Call::Command(command.to_owned()))
}

// The signed cursor points to the output. Re-establish its call in the checked
// rollout rather than trusting a command supplied with the detail request.
pub(super) fn detail(
    file: &mut File,
    thread: Uuid,
    header_end: u64,
    offset: u64,
    output: &Value,
) -> Result<Value> {
    let start = page_window_start(file, offset, header_end)?;
    let start = super::previous_turn_start(file, start, header_end)?.unwrap_or(start);
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::new(file.take((offset - start).min(2 * WINDOW)));
    let mut calls = TurnItems::new(thread);
    let mut line = String::new();
    loop {
        line.clear();
        if read_line_bounded(&mut reader, &mut line, MAX_RECORD_LINE_BYTES)? == 0 {
            break;
        }
        if let Ok(record) = serde_json::from_str::<Value>(&line) {
            check_thread(&record["payload"], thread)?;
            calls.observe(&record);
        }
    }
    calls.observe(output).context("history item changed")
}
