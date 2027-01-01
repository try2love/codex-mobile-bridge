//! Read-only projection for the shared history cache. Raw events stay in this crate.
use super::{
    ClaudeCliStore, HistoryEvent, MAX_PAGE_BYTES, SyncPage, event_text, read_bounded_line, timing,
};
use anyhow::{Context, Result, ensure};
use bridge_domain::claude::{ClaudeSyncRole, ClaudeSyncRow as SyncRow};
use edits::edit_evidence;
use serde_json::Value;
use std::{
    collections::HashMap,
    io::BufReader,
    path::{Path, PathBuf},
};

mod edits;

fn primary(event: &Value) -> bool {
    matches!(event["type"].as_str(), Some("assistant" | "user"))
        && ["isSidechain", "isMeta", "isSynthetic"]
            .iter()
            .all(|name| event.get(name).is_none_or(|value| value == false))
}

fn label(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| {
        !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
    })
}

pub(super) fn block_text(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    let text = value
        .as_array()?
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

fn project(events: &[HistoryEvent], native: &str, include_edits: bool) -> Result<Vec<SyncRow>> {
    let mut rows = Vec::new();
    let mut turn = None;
    let mut calls: HashMap<&str, Option<&str>> = HashMap::new();
    for HistoryEvent { data: event, clock } in events {
        if !primary(event) {
            continue;
        }
        ensure!(
            event.get("sessionId").is_none_or(|id| id == native),
            "Claude 会话标识变化"
        );
        let message = &event["message"];
        let Some(id) = label(&event["uuid"]).or_else(|| label(&message["id"])) else {
            continue;
        };
        let user = event["type"] == "user";
        let timestamp = label(&event["timestamp"]).map(str::to_owned);
        for (index, block) in message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if include_edits && let Some(edit) = edit_evidence(event, block, user) {
                rows.push(SyncRow {
                    key: format!("{id}:edit:{index}"),
                    turn: turn.unwrap_or(id).to_owned(),
                    role: ClaudeSyncRole::Activity,
                    text: String::new(),
                    timestamp: timestamp.clone(),
                    model: None,
                    effort: None,
                    completed: false,
                    turn_started_at: None,
                    turn_completed_at: None,
                    command: None,
                    edit: Some(edit),
                });
                continue;
            }
            if !user
                && block["type"] == "tool_use"
                && let Some(call) = label(&block["id"])
            {
                let command = block["input"]["command"].as_str().filter(|cmd| {
                    block["name"] == "Bash" && !cmd.trim().is_empty() && cmd.len() <= 16 * 1024
                });
                if calls.len() < 256 || calls.contains_key(call) {
                    calls
                        .entry(call)
                        .and_modify(|entry| *entry = None)
                        .or_insert(command);
                }
            }
            if user
                && block["type"] == "tool_result"
                && let Some(call) = label(&block["tool_use_id"])
                && let Some(Some(command)) = calls.remove(call)
                && let Some(output) = block_text(&block["content"])
            {
                rows.push(SyncRow {
                    key: format!("{id}:bash:{call}"),
                    turn: turn.unwrap_or(id).to_owned(),
                    role: ClaudeSyncRole::Activity,
                    text: output,
                    timestamp: timestamp.clone(),
                    model: None,
                    effort: None,
                    completed: false,
                    turn_started_at: None,
                    turn_completed_at: None,
                    command: Some(command.to_owned()),
                    edit: None,
                });
            }
        }
        let Some(text) = event_text(event) else {
            continue;
        };
        if user {
            calls.clear();
            turn = Some(id);
        }
        let mut row = SyncRow {
            key: format!("{id}:text:0"),
            turn: turn.unwrap_or(id).to_owned(),
            role: if user {
                ClaudeSyncRole::User
            } else {
                ClaudeSyncRole::Assistant
            },
            text,
            timestamp,
            model: None,
            effort: None,
            completed: false,
            turn_started_at: clock.map(|value| value.start),
            turn_completed_at: clock.map(|value| value.end),
            command: None,
            edit: None,
        };
        if !user {
            row.model = label(&message["model"])
                .filter(|model| *model != "<synthetic>")
                .map(str::to_owned);
            row.effort = label(&message["effort"])
                .filter(|value| matches!(*value, "low" | "medium" | "high" | "xhigh" | "max"))
                .map(str::to_owned);
            row.completed = clock.is_some()
                || (message["stop_reason"] == "end_turn" && timing::main_reply(event));
            if row.completed {
                calls.clear();
            }
        }
        rows.push(row);
    }
    ensure!(rows.len() <= 4096, "Claude 历史窗口过大");
    Ok(rows)
}

impl ClaudeCliStore {
    pub fn sync_history(&self, id: &str, before: Option<&str>, limit: usize) -> Result<SyncPage> {
        self.sync_page(id, before, limit, false)
    }

    /// The helper wire carries only the original public text and Bash rows.
    pub fn local_sync_history(
        &self,
        id: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<SyncPage> {
        self.sync_page(id, before, limit, true)
    }

    fn sync_page(
        &self,
        id: &str,
        before: Option<&str>,
        limit: usize,
        include_edits: bool,
    ) -> Result<SyncPage> {
        let window = self.history_window(id, before, limit, true)?;
        let rows = project(
            &window.events,
            &window.session.native_id.to_string(),
            include_edits,
        )?;
        Ok(SyncPage {
            session_guard: window.session_guard,
            session: window.session,
            rows,
            history: window.history,
        })
    }

    /// Project reads require a consistent native session, primary cwd and Claude
    /// project folder. A selected profile or a sidechain cwd alone grants nothing.
    pub fn history_project(&self, id: &str) -> Result<PathBuf> {
        let native = self
            .session_uuid(id)
            .context("Claude 会话标识无效")?
            .to_string();
        let file = self.resolve(id)?;
        ensure!(!file.archived, "Claude 归档仅供查看历史");
        let folder = file.path.parent().context("Claude 项目目录不可用")?;
        bridge_platform::inspect_local_directory(folder)?;
        let opened = bridge_platform::open_readonly_file_nofollow(&file.path)?;
        ensure!(
            opened.metadata()?.is_file()
                && bridge_platform::opened_file_path(&opened)? == file.path.canonicalize()?,
            "Claude 记录位置已变化"
        );
        self.confirm_unchanged(&file, &opened)?;
        let mut reader = BufReader::new(opened);
        let mut line = Vec::new();
        let mut cwd = None;
        while let Some(size) = read_bounded_line(&mut reader, &mut line, MAX_PAGE_BYTES)? {
            ensure!(size <= MAX_PAGE_BYTES, "Claude 项目记录过大");
            let event: Value = serde_json::from_slice(&line)?;
            if !primary(&event) {
                continue;
            }
            ensure!(event["sessionId"] == native, "Claude 会话标识不匹配");
            if let Some(path) = event["cwd"].as_str() {
                ensure!(
                    cwd.as_deref().is_none_or(|prior| prior == path),
                    "Claude 工作目录已变化"
                );
                if cwd.is_none() {
                    cwd = Some(path.to_owned());
                }
            }
        }
        self.confirm_unchanged(&file, reader.get_ref())?;
        let cwd = cwd.context("Claude 会话没有工作目录")?;
        let path = Path::new(&cwd);
        ensure!(
            path.is_absolute() && path.parent().is_some(),
            "Claude 项目路径无效"
        );
        let slug: String = cwd
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect();
        ensure!(
            folder.file_name().and_then(|name| name.to_str()) == Some(&slug),
            "Claude 项目与记录位置不匹配"
        );
        bridge_platform::inspect_local_directory(path)?;
        Ok(path.canonicalize()?)
    }
}
