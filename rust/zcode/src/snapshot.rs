use crate::presentation::{composer_presentation, map_attachments};
use crate::remote_history::valid_identifier;
use crate::reply_metadata::ReplyMetadata;
use crate::rpc_codec::MAX_SAFE_REQUEST_ID;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn access_label(mode: &str) -> Option<&'static str> {
    match mode {
        "build" => Some("变更前确认"),
        "guarded" => Some("自主模式"),
        "yolo" => Some("完全访问"),
        _ => None,
    }
}

pub(super) fn map_turn_state(state: Option<&str>) -> Option<&'static str> {
    match state {
        Some("running") => Some("inProgress"),
        Some("completedSuccess") => Some("completed"),
        Some("completedInterrupted") => Some("interrupted"),
        Some("failed") => Some("failed"),
        _ => None,
    }
}

pub(super) fn turn_key(row: &Map<String, Value>) -> Option<&str> {
    row.get("productTurnId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .or_else(|| {
            row.get("turnId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
        })
}

fn as_obj(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}

fn project_available(workspace: &str) -> bool {
    !workspace.is_empty() && Path::new(workspace).is_absolute() && Path::new(workspace).is_dir()
}

fn format_live_tool_field(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    match value {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) if items.is_empty() => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendModes {
    pub send: bool,
    pub queue: bool,
    pub steer: bool,
}

fn valid_counter(value: &Value) -> bool {
    value.as_u64().is_some_and(|n| n <= MAX_SAFE_REQUEST_ID)
}

fn identifier(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| valid_identifier(id))
}

fn valid_control(control: &Value) -> bool {
    matches!(
        control["phase"].as_str(),
        Some(
            "draft"
                | "prewarming"
                | "running"
                | "completedSuccess"
                | "completedInterrupted"
                | "error"
        )
    ) && control["sessionEnded"].is_boolean()
        && control["canStop"].is_boolean()
        && matches!(
            control["stopState"].as_str(),
            Some("idle" | "stoppable" | "stopping")
        )
        && matches!(
            control["stopTargetKind"].as_str(),
            Some(
                "assistant"
                    | "tool"
                    | "subagent"
                    | "compact"
                    | "goalVerifier"
                    | "goalContinuation"
                    | "turnSteer"
                    | "mixed"
                    | "unknown"
            )
        )
        && ["lastError", "apiRetry"].iter().all(|key| {
            control
                .get(key)
                .is_some_and(|v| v.is_null() || v.is_object())
        })
        && control["activeWorks"].as_array().is_some_and(|works| {
            works.iter().all(|work| {
                matches!(
                    work["kind"].as_str(),
                    Some(
                        "primaryTurn"
                            | "foregroundSubagent"
                            | "compact"
                            | "goalVerifier"
                            | "goalContinuation"
                            | "turnSteer"
                    )
                ) && work["startedAt"].is_number()
                    && work
                        .get("foregroundExecutionId")
                        .is_none_or(|v| identifier(v).is_some())
            })
        })
}

fn valid_queue(queue: &Value) -> bool {
    let mut ids = HashSet::new();
    queue["autoDrain"].is_boolean()
        && queue
            .get("pauseReason")
            .is_none_or(|v| matches!(v.as_str(), Some("stopped" | "manual" | "error")))
        && queue["items"].as_array().is_some_and(|items| {
            items.iter().all(|item| {
                identifier(&item["queueItemId"]).is_some_and(|id| ids.insert(id))
                    && identifier(&item["sourceCommandId"]).is_some()
                    && identifier(&item["clientId"]).is_some()
                    && item["text"].is_string()
                    && matches!(
                        item["kind"].as_str(),
                        Some("sendText" | "sendGoalCommand" | "compact")
                    )
                    && matches!(
                        item["dispatch"]["state"].as_str(),
                        Some("queued" | "reserved" | "promoting")
                    )
            })
        })
}

// An option's ID can grant a persistent mode independently of its display kind.
fn permission_decisions(payload: &Value) -> Option<Vec<Value>> {
    let mut ids = HashSet::new();
    let mut decisions = Vec::new();
    for option in payload["options"].as_array()? {
        let id = identifier(&option["optionId"])?;
        let label = option["label"].as_str()?.trim();
        if label.is_empty() || !ids.insert(id) {
            return None;
        }
        let decision = match option["kind"].as_str()? {
            "allowOnce" => "allow",
            "deny" => "deny",
            "allowAlways" | "custom" => continue,
            _ => return None,
        };
        if matches!(
            id,
            "fullAccess" | "allowAndSwitchGuarded" | "workflowRefine"
        ) {
            return None;
        }
        if let Some(response) = option.get("response")
            && (response["decision"] != decision
                || response.get("modifiedInput").is_some()
                || response
                    .get("permissionUpdates")
                    .is_some_and(|updates| !updates.as_array().is_some_and(Vec::is_empty)))
        {
            return None;
        }
        decisions.push(json!({"id": id, "label": label}));
    }
    Some(decisions)
}

// Validate the entire batch before publishing any choices. In particular, a
// later duplicate can make the first otherwise valid interaction ambiguous.
fn project_interactions(interactions: &[Value]) -> Option<Vec<Value>> {
    let mut ids = HashSet::new();
    let mut requests = Vec::new();
    for interaction in interactions {
        let id = identifier(&interaction["interactionId"])?;
        let anchor = interaction.get("anchorRowId")?;
        let payload = &interaction["payload"];
        if !ids.insert(id)
            || (!anchor.is_null() && !valid_counter(anchor))
            || !interaction["createdAt"].is_number()
            || interaction["kind"] != payload["kind"]
        {
            return None;
        }
        let request = match payload["kind"].as_str()? {
            "permission" => {
                identifier(&payload["toolCallId"])?;
                payload["summary"].as_str()?;
                let tool = payload["toolName"].as_str()?.trim();
                if tool.is_empty() {
                    return None;
                }
                json!({"id": id, "tool": tool, "input": payload.get("detail")?,
                    "decisions": permission_decisions(payload)?})
            }
            "userInput" => {
                payload["prompt"].as_str()?;
                payload["freeText"].as_bool()?;
                if let Some(options) = payload.get("options") {
                    let mut option_ids = HashSet::new();
                    for option in options.as_array()? {
                        let option_id = identifier(&option["optionId"])?;
                        if !option_ids.insert(option_id)
                            || option["label"].as_str()?.trim().is_empty()
                        {
                            return None;
                        }
                    }
                }
                let tool = payload["toolName"].as_str().unwrap_or("等待确认");
                let input = payload
                    .get("input")
                    .filter(|v| !v.is_null())
                    .unwrap_or(payload);
                json!({"id": id, "tool": tool, "input": input, "needsInput": true})
            }
            _ => return None,
        };
        requests.push(request);
    }
    Some(requests)
}

/// V4 transport and conversation snapshots have independent protocol versions.
/// Incomplete current snapshots can display history but cannot establish idle state.
pub fn project_snapshot(
    snapshot: &Value,
    workspace: &str,
    reply_models: Option<&BTreeMap<String, ReplyMetadata>>,
) -> Result<Value, &'static str> {
    let root = snapshot.as_object().ok_or("ZCode 快照格式无效")?;
    if snapshot["protocolVersion"].as_u64() != Some(1) {
        return Err("ZCode 会话快照协议版本不兼容");
    }
    let session_id = root
        .get("sessionId")
        .and_then(identifier)
        .ok_or("ZCode 快照缺少 sessionId")?;
    let rows = as_obj(root.get("rows")).ok_or("ZCode 快照缺少 rows")?;
    let window = rows
        .get("window")
        .and_then(Value::as_array)
        .ok_or("ZCode 快照缺少 rows.window")?;
    let total_count = rows
        .get("totalCount")
        .and_then(Value::as_u64)
        .unwrap_or(window.len() as u64);
    let pending_interactions = snapshot["pendingInteractions"].as_array();
    let projected_requests = pending_interactions.and_then(|items| project_interactions(items));
    let log_epoch = root.get("logEpoch").cloned().unwrap_or(Value::Null);
    let revision = root.get("revision").cloned().unwrap_or(Value::Null);
    let seq = root.get("seq").cloned().unwrap_or(Value::Null);

    let is_project_available = project_available(workspace);

    let mut turns = Vec::new();
    let mut headers: BTreeMap<String, &Map<String, Value>> = BTreeMap::new();
    for row_val in window {
        let Some(row) = row_val.as_object() else {
            continue;
        };
        if row.get("kind").and_then(Value::as_str) == Some("turnHeader") {
            let turn_id = row
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let raw_state = row.get("state").and_then(Value::as_str);
            let status = map_turn_state(raw_state)
                .or(raw_state.filter(|s| !s.is_empty()))
                .unwrap_or("unknown");
            turns.push(json!({
                "turnId": turn_id,
                "sequence": row.get("rowId").cloned().unwrap_or(Value::Null),
                "status": status,
            }));
            if let Some(header_key) = turn_key(row) {
                headers.insert(header_key.to_owned(), row);
            }
        }
    }

    let mut messages = Vec::new();
    let mut max_created_at = 0_i64;
    for row_val in window {
        let Some(row) = row_val.as_object() else {
            continue;
        };
        if let Some(created) = row.get("createdAt").and_then(Value::as_i64)
            && created > max_created_at
        {
            max_created_at = created;
        }
        if row.get("visibility").and_then(Value::as_str) != Some("visible") {
            continue;
        }
        let kind = row.get("kind").and_then(Value::as_str).unwrap_or_default();
        let role = match kind {
            "userInput" => "user",
            "assistantText" => "assistant",
            "reasoning" => "reasoning",
            "toolCall" => "activity",
            _ => continue,
        };
        let row_id_display = match row.get("rowId") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        };
        let mut message = Map::new();
        message.insert(
            "id".into(),
            Value::String(format!("zcode:{session_id}:{row_id_display}")),
        );
        message.insert("role".into(), Value::String(role.into()));
        message.insert(
            "text".into(),
            Value::String(
                row.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            ),
        );

        if let Some(tid) = turn_key(row) {
            message.insert("turnId".into(), Value::String(tid.to_owned()));
            if let Some(header) = headers.get(tid) {
                let turn_status = map_turn_state(header.get("state").and_then(Value::as_str))
                    .unwrap_or("unknown");
                message.insert("turnStatus".into(), Value::String(turn_status.into()));
                if let Some(started) = header.get("startedAt").filter(|v| !v.is_null()) {
                    message.insert("turnStartedAt".into(), started.clone());
                }
                if let Some(ended) = header.get("endedAt").filter(|v| !v.is_null()) {
                    message.insert("turnCompletedAt".into(), ended.clone());
                }
            }
        }

        if matches!(kind, "userInput" | "assistantText")
            && let Some(created_at) = row.get("createdAt").filter(|v| !v.is_null())
        {
            message.insert("timestamp".into(), created_at.clone());
        }

        if kind == "assistantText" {
            if let Some(model) = row
                .get("model")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                message.insert("model".into(), Value::String(model.to_owned()));
            }
            if let (Some(models), Some(entity_id)) =
                (reply_models, row.get("entityId").and_then(Value::as_str))
                && let Some(meta) = models.get(entity_id)
            {
                message.insert("model".into(), Value::String(meta.model.clone()));
                if let Some(effort) = &meta.effort {
                    message.insert("effort".into(), Value::String(effort.clone()));
                }
            }
        }

        if kind == "toolCall" {
            let input_val = row
                .get("inputText")
                .filter(|v| !v.is_null() && v.as_str() != Some(""))
                .or_else(|| row.get("input"));
            let f0 = format_live_tool_field(input_val);
            let f1 = format_live_tool_field(row.get("output"));
            let f2 = format_live_tool_field(row.get("error"));
            let in_len = f0.chars().count();
            let has_rest = !f1.is_empty() || !f2.is_empty();
            let out_offset = in_len + if in_len > 0 && has_rest { 1 } else { 0 };
            let combined = [f0, f1, f2]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let title = row
                .get("toolName")
                .and_then(Value::as_str)
                .unwrap_or("执行过程");
            message.insert("title".into(), Value::String(title.to_owned()));
            message.insert("text".into(), Value::String(combined));
            message.insert("activityInputLength".into(), json!(in_len));
            message.insert("activityOutputOffset".into(), json!(out_offset));
            if let Some(tool_name) = row
                .get("toolName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let truncated: String = tool_name.chars().take(160).collect();
                message.insert("toolName".into(), Value::String(truncated));
            }
        }

        if let Some(raw_attachments) = row
            .get("attachments")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
        {
            let mapped = map_attachments(
                session_id,
                raw_attachments,
                row.get("sourceCommandId").and_then(Value::as_str),
            );
            message.insert(
                "attachments".into(),
                serde_json::to_value(mapped).unwrap_or_else(|_| json!([])),
            );
        }

        if let Some(entity_id) = row
            .get("entityId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let target = serde_json::to_string(&json!({
                "rowId": row.get("rowId").cloned().unwrap_or(Value::Null),
                "entityId": entity_id,
                "logEpoch": log_epoch,
            }))
            .unwrap_or_default();
            if let Some(actions) = as_obj(row.get("actions")) {
                if kind == "assistantText"
                    && actions.get("canFork").and_then(Value::as_bool) == Some(true)
                {
                    message.insert("forkMessageId".into(), Value::String(target.clone()));
                }
                if kind == "userInput"
                    && actions.get("canEdit").and_then(Value::as_bool) == Some(true)
                {
                    message.insert("editMessageId".into(), Value::String(target));
                }
            }
        }

        messages.push(Value::Object(message));
    }

    let control_obj = as_obj(root.get("control"));
    let config_obj = as_obj(root.get("config"));
    let queue_items = as_obj(root.get("queue"))
        .and_then(|q| q.get("items"))
        .and_then(Value::as_array);
    let works = control_obj
        .and_then(|c| c.get("activeWorks"))
        .and_then(Value::as_array);

    let latest_header = window
        .iter()
        .rev()
        .filter_map(Value::as_object)
        .find(|row| row.get("kind").and_then(Value::as_str) == Some("turnHeader"));
    let latest_turn = turns
        .last()
        .and_then(|t| t.get("status"))
        .and_then(Value::as_str);

    let routing = snapshot["inputRouting"]["mode"].as_str();
    let runtime_known = valid_counter(&seq)
        && valid_counter(&revision)
        && identifier(&log_epoch).is_some()
        && projected_requests.is_some()
        && valid_control(&snapshot["control"])
        && valid_queue(&snapshot["queue"])
        && matches!(
            routing,
            Some("startNow" | "enqueue" | "guide" | "choice" | "reject")
        )
        && latest_header.is_none_or(|header| {
            map_turn_state(header.get("state").and_then(Value::as_str)).is_some()
        });

    let has_works = works.is_some_and(|list| !list.is_empty());
    let has_queue = queue_items.is_some_and(|list| !list.is_empty());
    let has_pending = pending_interactions.is_some_and(|items| !items.is_empty());
    let active = has_works
        || has_pending
        || has_queue
        || matches!(
            snapshot["control"]["phase"].as_str(),
            Some("running" | "prewarming")
        )
        || snapshot["control"]["stopState"] != "idle"
        || !snapshot["control"]["apiRetry"].is_null()
        || latest_turn == Some("inProgress");

    let send_modes = SendModes {
        send: runtime_known && !active && routing == Some("startNow"),
        queue: runtime_known
            && matches!(routing, Some("startNow" | "enqueue" | "guide" | "choice"))
            && !has_pending,
        steer: runtime_known
            && has_works
            && matches!(routing, Some("enqueue" | "guide"))
            && !has_pending,
    };

    let error_obj = control_obj
        .filter(|c| c.get("phase").and_then(Value::as_str) == Some("error"))
        .and_then(|c| as_obj(c.get("lastError")));

    if let Some(error) = error_obj {
        let mut text = error
            .get("message")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("ZCode 原生任务执行失败")
            .to_owned();
        if error.get("code").and_then(Value::as_str) == Some("3009")
            && as_obj(error.get("attribution"))
                .and_then(|a| a.get("reason"))
                .and_then(Value::as_str)
                == Some("rate_limited")
        {
            text = "ZCode 模型服务繁忙（3009）：已达到并发限制。请稍后手动发送，或在 ZCode 中切换模型。".into();
        }
        let at_display = match error.get("at") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => "current".into(),
            Some(other) => other.to_string(),
        };
        messages.push(json!({
            "id": format!("zcode:{session_id}:error:{at_display}"),
            "role": "error",
            "text": text,
        }));
    }

    let verified_interactions = pending_interactions.filter(|_| projected_requests.is_some());
    let requests = projected_requests.unwrap_or_default();

    let foreground: Vec<&str> = works
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter_map(|w| w.get("foregroundExecutionId").and_then(Value::as_str))
        .filter(|id| !id.is_empty())
        .collect();

    let goal = as_obj(root.get("goal")).and_then(|g| {
        let target_id = g.get("targetId")?;
        let objective = g.get("objective")?;
        let raw_status = g.get("status").and_then(Value::as_str).unwrap_or_default();
        let mapped_status = match raw_status {
            "verified" => "complete",
            "verifying" | "notSatisfied" => "active",
            "failed" => "blocked",
            other => other,
        };
        Some(json!({
            "goalId": target_id,
            "objective": objective,
            "status": mapped_status,
        }))
    });

    let config_model = config_obj
        .and_then(|c| c.get("model"))
        .cloned()
        .unwrap_or(Value::Null);
    let usage = as_obj(root.get("usage"))
        .and_then(|u| as_obj(u.get("contextWindow")))
        .filter(|cw| !cw.is_empty())
        .and_then(|cw| {
            let used = cw.get("usedTokens")?;
            let max = cw.get("maxTokens")?;
            let mut u = Map::new();
            u.insert("usedTokens".into(), used.clone());
            u.insert("contextWindow".into(), max.clone());
            u.insert("measurement".into(), json!("native"));
            u.insert("model".into(), config_model.clone());
            for key in ["autoCompactThresholdTokens", "cache"] {
                if let Some(val) = cw.get(key) {
                    u.insert(key.into(), val.clone());
                }
            }
            Some(Value::Object(u))
        });

    let provider_part = config_obj
        .and_then(|c| c.get("provider"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let model_part = config_obj
        .and_then(|c| c.get("model"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let joined_model = [provider_part, model_part]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("/");

    let mode_str = config_obj
        .and_then(|c| c.get("mode"))
        .and_then(Value::as_str);
    let plan_enabled = config_obj
        .and_then(|c| c.get("planEnabled"))
        .and_then(Value::as_bool)
        == Some(true);
    let collaboration_mode = if plan_enabled || mode_str == Some("plan") {
        "plan"
    } else {
        "default"
    };

    let compact_allowed = as_obj(root.get("availability"))
        .and_then(|a| as_obj(a.get("compact")))
        .and_then(|c| c.get("allowed"))
        .and_then(Value::as_bool)
        == Some(true);

    let can_stop = runtime_known
        && snapshot["control"]["canStop"] == true
        && snapshot["control"]["stopState"] == "stoppable"
        && foreground.len() == 1;

    let stop_target = if can_stop {
        json!({"executionId": foreground[0]})
    } else {
        json!({})
    };

    let title = as_obj(root.get("meta"))
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default();

    let session_status = if runtime_known && active {
        "active"
    } else if runtime_known {
        "idle"
    } else {
        "unknown"
    };

    let turn_status = if error_obj.is_some() {
        "failed"
    } else if !runtime_known {
        "unknown"
    } else if active {
        "inProgress"
    } else {
        "completed"
    };

    let any_send = send_modes.send || send_modes.queue || send_modes.steer;
    let compact_cap = runtime_known && !active && !has_queue && compact_allowed;

    let mut result = json!({
        "session": {
            "id": session_id,
            "provider": "zcode",
            "host": "local",
            "cwd": workspace,
            "title": title,
            "status": session_status,
            "backend": "desktop",
            "requests": requests,
            "turnStatus": turn_status,
            "model": joined_model,
            "modelDisplayName": config_obj.and_then(|c| c.get("model")).cloned().unwrap_or(Value::Null),
            "effort": config_obj.and_then(|c| c.get("thought")).cloned().unwrap_or(Value::Null),
            "composerCapabilities": crate::presentation::ComposerCapabilities::default(),
            "runtimeKnown": runtime_known,
            "permissionMode": config_obj.and_then(|c| c.get("mode")).cloned().unwrap_or(Value::Null),
            "permissionLabel": mode_str.and_then(access_label),
            "collaborationMode": collaboration_mode,
            "goal": goal,
            "contextUsage": usage,
            "contextUsageStatus": if usage.is_some() { "available" } else { "unavailable" },
            "stopTarget": stop_target,
            "updatedAt": max_created_at,
        },
        "messages": messages,
        "requests": verified_interactions.map(Vec::as_slice).unwrap_or_default(),
        "control": control_obj.cloned().map(Value::Object).unwrap_or_else(|| json!({})),
        "turns": turns,
        "native": {
            "revision": revision,
            "seq": seq,
            "logEpoch": log_epoch,
        },
        "history": {
            "hasMore": total_count > window.len() as u64,
        },
        "capabilities": {
            "send": any_send,
            "sendModes": send_modes,
            "stop": can_stop,
            "attachments": true,
            "uploadFiles": true,
            "resume": true,
            "models": true,
            "effort": true,
            "projectReferences": is_project_available,
            "queue": send_modes.queue,
            "steer": send_modes.steer,
            "skills": true,
            "permissions": mode_str.and_then(access_label).is_some(),
            "tasks": true,
            "rename": true,
            "fork": true,
            "editMessage": true,
            "compact": compact_cap,
            "plan": true,
            "goal": true,
            "goalEdit": false,
            "create": true,
        }
    });

    if !is_project_available {
        result["notice"] = json!("原项目目录已不可用；文字会话仍可继续，项目文件和 Git 暂不可用。");
    }
    Ok(result)
}

pub fn detached_session(row: &Value, workspace: &str) -> Value {
    let mut base = row.as_object().cloned().unwrap_or_default();
    let native_rename = base
        .remove("nativeRename")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let model = base.get("model").and_then(Value::as_str);
    let effort = base.get("effort").and_then(Value::as_str);
    let presentation = composer_presentation(model, effort);

    base.insert("provider".into(), json!("zcode"));
    base.insert("host".into(), json!("local"));
    base.insert("cwd".into(), json!(workspace));
    base.insert("backend".into(), json!("desktop"));
    base.insert(
        "modelDisplayName".into(),
        json!(presentation.model_display_name),
    );
    base.insert(
        "composerCapabilities".into(),
        serde_json::to_value(presentation.composer_capabilities).unwrap(),
    );
    if let Some(eff) = presentation.effort {
        base.insert("effort".into(), json!(eff));
    }
    base.insert("status".into(), json!("unknown"));
    base.insert("runtimeKnown".into(), json!(false));
    base.insert("requests".into(), json!([]));
    base.insert("connectionState".into(), json!("detached"));
    base.insert(
        "capabilities".into(),
        json!({
            "send": false,
            "resume": true,
            "plan": false,
            "goal": false,
            "rename": native_rename,
        }),
    );
    Value::Object(base)
}

#[cfg(test)]
mod tests {
    use super::{detached_session, project_interactions, project_snapshot};
    use crate::rpc_codec::MAX_SAFE_REQUEST_ID;
    use serde_json::{Value, json};

    fn base_snapshot() -> Value {
        json!({
            "protocolVersion": 1,
            "sessionId": "sess_test",
            "revision": 1,
            "seq": 2,
            "logEpoch": "epoch",
            "control": {"phase": "completedSuccess", "sessionEnded": true, "canStop": false,
                "stopState": "idle", "stopTargetKind": "unknown", "activeWorks": [],
                "lastError": null, "apiRetry": null},
            "rows": {"totalCount": 0, "window": []},
            "pendingInteractions": [],
            "inputRouting": {"mode": "startNow"},
            "availability": {"compact": {"allowed": true}},
            "queue": {"items": [], "autoDrain": true},
        })
    }

    #[test]
    fn a_current_snapshot_requires_explicit_interactions_and_control_state() {
        let mut missing = base_snapshot();
        missing.as_object_mut().unwrap().remove("protocolVersion");
        assert!(project_snapshot(&missing, "/project", None).is_err());
        for value in [json!(3), json!("1"), Value::Null] {
            missing["protocolVersion"] = value;
            assert!(project_snapshot(&missing, "/project", None).is_err());
        }
        for (parent, field) in [
            ("", "pendingInteractions"),
            ("", "revision"),
            ("", "logEpoch"),
            ("", "seq"),
            ("/queue", "autoDrain"),
            ("/control", "stopState"),
            ("/control", "phase"),
        ] {
            let mut snap = base_snapshot();
            snap.pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            let detail = project_snapshot(&snap, "/project", None).unwrap();
            assert_eq!(detail["session"]["runtimeKnown"], false, "{field}");
            for key in ["send", "queue", "steer", "stop", "compact"] {
                assert_eq!(detail["capabilities"][key], false, "{field}:{key}");
            }
        }
        for (pointer, value) in [
            ("/pendingInteractions", json!({})),
            ("/control/phase", json!("idle")),
            ("/queue/autoDrain", json!(1)),
            ("/pendingInteractions", json!([null])),
        ] {
            let mut snap = base_snapshot();
            *snap.pointer_mut(pointer).unwrap() = value;
            let detail = project_snapshot(&snap, "/project", None).unwrap();
            assert_eq!(detail["session"]["runtimeKnown"], false, "{pointer}");
            assert_eq!(detail["capabilities"]["send"], false);
        }
    }

    #[test]
    fn only_current_unambiguous_interactions_project_choices() {
        let mut snap = base_snapshot();
        let permission = json!({
            "interactionId":"req", "kind":"permission", "anchorRowId":null, "createdAt":42,
            "payload":{"kind":"permission", "toolCallId":"call", "toolName":"Bash",
                "summary":"Test", "detail":{}, "options":[
                    {"optionId":"once", "label":"Allow once", "kind":"allowOnce"},
                    {"optionId":"deny", "label":"Deny", "kind":"deny"}
                ]}
        });
        for (pointer, value) in [
            ("/payload/kind", json!("userInput")),
            ("/payload/toolCallId", Value::Null),
            ("/payload/options/1/optionId", json!("once")),
            ("/payload/options/0/optionId", json!("fullAccess")),
            ("/payload/options/0/optionId", json!("workflowRefine")),
            (
                "/payload/options/0/optionId",
                json!("allowAndSwitchGuarded"),
            ),
            ("/createdAt", Value::Null),
        ] {
            let mut invalid = permission.clone();
            *invalid.pointer_mut(pointer).unwrap() = value;
            snap["pendingInteractions"] = json!([invalid]);
            let detail = project_snapshot(&snap, "/project", None).unwrap();
            assert_eq!(detail["session"]["requests"], json!([]), "{pointer}");
            assert_eq!(detail["requests"], json!([]), "{pointer}");
            assert_eq!(detail["capabilities"]["send"], false);
        }
        for response in [
            json!({"decision":"deny"}),
            json!({"decision":"allow","modifiedInput":{}}),
            json!({"decision":"allow","permissionUpdates":[{}]}),
        ] {
            let mut invalid = permission.clone();
            invalid["payload"]["options"][0]["response"] = response;
            assert!(project_interactions(&[invalid]).is_none());
        }
        snap["pendingInteractions"] = json!([permission, permission]);
        let detail = project_snapshot(&snap, "/project", None).unwrap();
        assert_eq!(detail["session"]["requests"], json!([]));
        assert_eq!(detail["capabilities"]["send"], false);
    }

    #[test]
    fn input_requests_require_current_prompt_and_unique_options() {
        let mut question = json!({
            "interactionId":"question", "kind":"userInput", "anchorRowId":1, "createdAt":42,
            "payload":{"kind":"userInput", "prompt":"Choose", "freeText":false,
                "options":[{"optionId":"a","label":"A"}, {"optionId":"b","label":"B"}]}
        });
        let requests = project_interactions(std::slice::from_ref(&question)).unwrap();
        assert_eq!(requests[0]["needsInput"], true);
        assert_eq!(requests[0]["input"]["prompt"], "Choose");
        question["payload"]["options"][1]["optionId"] = json!("a");
        assert!(project_interactions(std::slice::from_ref(&question)).is_none());
        question["payload"] = json!({"kind":"userInput", "request":{"prompt":"legacy"}});
        assert!(project_interactions(&[question]).is_none());
    }

    #[test]
    fn stop_needs_a_current_stoppable_foreground_and_verified_runtime() {
        let mut snap = base_snapshot();
        let work = json!({"kind":"primaryTurn", "startedAt":12, "foregroundExecutionId":"exec"});
        snap["control"]["activeWorks"] = json!([work]);
        snap["control"]["phase"] = json!("running");
        snap["control"]["sessionEnded"] = json!(false);
        snap["control"]["canStop"] = json!(true);
        snap["control"]["stopState"] = json!("stoppable");
        snap["control"]["stopTargetKind"] = json!("assistant");
        snap["inputRouting"]["mode"] = json!("guide");
        let detail = project_snapshot(&snap, "/project", None).unwrap();
        assert_eq!(detail["capabilities"]["stop"], true);
        assert_eq!(detail["capabilities"]["steer"], true);
        assert_eq!(detail["session"]["stopTarget"]["executionId"], "exec");
        for (pointer, value) in [
            ("/seq", json!(MAX_SAFE_REQUEST_ID + 1)),
            ("/control/activeWorks", json!([work, work])),
            ("/control/stopState", json!("stopping")),
            ("/control/activeWorks/0/kind", json!("legacy")),
            ("/queue/items", json!([{}])),
            ("/pendingInteractions", Value::Null),
        ] {
            let mut invalid = snap.clone();
            *invalid.pointer_mut(pointer).unwrap() = value;
            let detail = project_snapshot(&invalid, "/project", None).unwrap();
            assert_eq!(detail["capabilities"]["stop"], false, "{pointer}");
            assert_eq!(detail["session"]["stopTarget"], json!({}), "{pointer}");
        }
    }

    #[test]
    fn unknown_control_or_current_turn_does_not_authorize_idle_writes() {
        for (pointer, state) in [
            (Some("/control"), "completedSuccess"),
            (Some("/control/activeWorks"), "completedSuccess"),
            (Some("/queue"), "completedSuccess"),
            (Some("/queue/items"), "completedSuccess"),
            (None, "queued"),
            (None, "futureState"),
            (None, "completed"),
            (None, "interrupted"),
        ] {
            let mut snap = base_snapshot();
            if let Some(pointer) = pointer {
                *snap.pointer_mut(pointer).unwrap() = Value::Null;
            }
            snap["rows"] = json!({
                "totalCount": 1,
                "window": [{"kind": "turnHeader", "rowId": 1, "turnId": "latest", "state": state}]
            });
            let detail = project_snapshot(&snap, "/synthetic/project", None).unwrap();
            assert_eq!(detail["session"]["status"], "unknown", "{state}");
            assert_eq!(detail["session"]["runtimeKnown"], false, "{state}");
            assert_ne!(detail["session"]["turnStatus"], "completed", "{state}");
            for key in ["send", "queue", "steer", "compact"] {
                assert_eq!(detail["capabilities"][key], false, "{state}:{key}");
            }
            assert_eq!(detail["capabilities"]["sendModes"]["send"], false);
            assert_eq!(detail["capabilities"]["sendModes"]["queue"], false);
            assert_eq!(detail["capabilities"]["sendModes"]["steer"], false);
        }
    }

    #[test]
    fn old_unknown_turn_does_not_hide_verified_current_idle_or_permission_choices() {
        let mut snap = base_snapshot();
        snap["rows"] = json!({
            "totalCount": 2,
            "window": [
                {"kind": "turnHeader", "rowId": 1, "turnId": "old", "state": "futureState"},
                {"kind": "turnHeader", "rowId": 2, "turnId": "latest", "state": "completedSuccess"}
            ]
        });

        let detail = project_snapshot(&snap, "/synthetic/project", None).unwrap();
        assert_eq!(detail["session"]["runtimeKnown"], true);
        assert_eq!(detail["session"]["status"], "idle");
        assert_eq!(detail["turns"][0]["status"], "futureState");
        assert_eq!(detail["capabilities"]["sendModes"]["send"], true);
        assert_eq!(detail["capabilities"]["compact"], true);

        // Permission choices only expose allowOnce and deny, never inventing allowAlways
        snap["control"] = Value::Null;
        snap["pendingInteractions"] = json!([{
            "interactionId": "permission",
            "anchorRowId": null,
            "createdAt": 42,
            "kind": "permission",
            "payload": {
                "kind": "permission",
                "toolCallId": "call",
                "summary": "Test",
                "toolName": "Bash",
                "detail": {"command": "test"},
                "options": [
                    {"optionId": "once", "label": "Allow once", "kind": "allowOnce"},
                    {"optionId": "always", "label": "Always allow", "kind": "allowAlways"},
                    {"optionId": "deny", "label": "Deny", "kind": "deny"}
                ]
            }
        }]);
        let detail = project_snapshot(&snap, "/synthetic/project", None).unwrap();
        let decisions = detail["session"]["requests"][0]["decisions"]
            .as_array()
            .unwrap();
        let ids: Vec<&str> = decisions
            .iter()
            .map(|d| d["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["once", "deny"]);
    }

    #[test]
    fn upstream_rate_limit_failure_and_null_nested_objects_project_safely() {
        let mut snap = base_snapshot();
        snap["control"]["phase"] = json!("error");
        snap["control"]["sessionEnded"] = json!(false);
        snap["control"]["lastError"] = json!({
                "code": "3009",
                "message": "native busy",
                "at": 123,
                "attribution": {"reason": "rate_limited"}
        });
        snap["inputRouting"] = json!({"mode": "startNow"});
        let detail = project_snapshot(&snap, "/synthetic/project", None).unwrap();
        assert_eq!(detail["session"]["turnStatus"], "failed");
        assert_eq!(detail["capabilities"]["send"], true);
        let last_msg = detail["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last_msg["role"], "error");
        assert!(last_msg["text"].as_str().unwrap().contains("3009"));

        // Null nested objects and unknown turn state do not panic
        snap["rows"]["window"] = json!([
            {"kind": "turnHeader", "turnId": "t1", "rowId": 1, "state": "queued"},
            {"kind": "userInput", "rowId": 2, "entityId": "u1", "visibility": "visible", "text": "hi", "actions": null}
        ]);
        for field in [
            "control",
            "inputRouting",
            "queue",
            "usage",
            "meta",
            "config",
            "availability",
        ] {
            snap[field] = Value::Null;
        }
        let detail = project_snapshot(&snap, "/synthetic/project", None).unwrap();
        assert_eq!(
            detail["turns"],
            json!([{"turnId": "t1", "sequence": 1, "status": "queued"}])
        );
        assert_eq!(detail["session"]["title"], "");
        assert_eq!(detail["session"]["contextUsageStatus"], "unavailable");

        let detached = detached_session(
            &json!({"id": "sess_1", "model": "account:zai/GLM-5$low", "nativeRename": true}),
            "/synthetic/project",
        );
        assert_eq!(detached["modelDisplayName"], "GLM-5");
        assert_eq!(detached["effort"], "low");
        assert_eq!(detached["capabilities"]["rename"], true);
        assert_eq!(detached["capabilities"]["send"], false);
    }
}
