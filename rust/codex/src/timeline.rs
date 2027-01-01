use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

const MAX_ID_BYTES: usize = 256;
const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineDelta {
    pub thread_id: Uuid,
    pub turn_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub kind: TimelineDeltaKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimelineDeltaKind {
    TurnStarted,
    TurnCompleted,
    ItemStarted,
    ItemCompleted,
    AgentMessageDelta,
    CommandOutputDelta,
    ReasoningTextDelta,
    ReasoningSummaryDelta,
}

#[derive(Default)]
pub struct TimelineReducer {
    deltas: Vec<TimelineDelta>,
}

impl TimelineReducer {
    pub fn apply(&mut self, value: &Value, thread_id: Uuid) -> Option<TimelineDelta> {
        let delta = parse_delta(value, thread_id)?;
        if self.deltas.len() >= 256 {
            self.deltas.remove(0);
        }
        self.deltas.push(delta.clone());
        Some(delta)
    }

    pub fn snapshot(&self) -> Vec<TimelineDelta> {
        self.deltas.clone()
    }

    pub fn clear(&mut self) {
        self.deltas.clear();
    }
}

fn bounded_id(value: &Value) -> Option<&str> {
    let value = value.as_str()?;
    (!value.trim().is_empty()
        && value.len() <= MAX_ID_BYTES
        && !value.chars().any(char::is_control))
    .then_some(value)
}

// Borrow the validated fields so the watcher can decide whether to refresh
// without copying each delta or deserializing the turn's full item list.
pub(super) struct NativeDelta<'a> {
    kind: TimelineDeltaKind,
    turn_id: &'a str,
    item_id: Option<&'a str>,
    status: Option<&'a str>,
    text: Option<&'a str>,
}

// Some current item kinds carry no status. Keep a missing status distinct
// from an unknown item or an invalid status on a tool call.
fn item_status(item: &Value) -> Option<Option<&str>> {
    let kind = item["type"].as_str()?;
    let status = item["status"].as_str();
    let valid = match kind {
        "commandExecution" | "fileChange" => matches!(
            status,
            Some("inProgress" | "completed" | "failed" | "declined")
        ),
        "mcpToolCall" | "dynamicToolCall" => {
            matches!(status, Some("inProgress" | "completed" | "failed"))
        }
        "collabAgentToolCall" => matches!(
            status,
            Some("inProgress" | "completed" | "failed" | "interrupted")
        ),
        "imageGeneration" => {
            return status.map(|s| matches!(s, "inProgress" | "completed" | "failed").then_some(s));
        }
        "userMessage" | "hookPrompt" | "agentMessage" | "functionCallOutput" | "plan"
        | "reasoning" | "subAgentActivity" | "webSearch" | "imageView" | "sleep"
        | "enteredReviewMode" | "exitedReviewMode" | "contextCompaction" => {
            item.get("status").is_none()
        }
        _ => false,
    };
    valid.then_some(status)
}

pub(super) fn current(value: &Value, expected_thread: Uuid) -> Option<NativeDelta<'_>> {
    use TimelineDeltaKind::*;
    if value.get("id").is_some() || expected_thread.is_nil() {
        return None;
    }
    let params = value.get("params")?;
    // Each method below checks every required field and the exact field count.
    // In particular a flat id must not accompany its nested replacement.
    let fields = params.as_object()?;
    if Uuid::parse_str(params["threadId"].as_str()?).ok()? != expected_thread {
        return None;
    }
    let method = value["method"].as_str()?;
    if matches!(method, "turn/started" | "turn/completed") {
        let turn = &params["turn"];
        if fields.len() != 2
            || !turn["items"].is_array()
            || turn.get("threadId").is_some()
            || turn.get("turnId").is_some()
        {
            return None;
        }
        let status = turn["status"].as_str()?;
        let kind = match (method, status) {
            ("turn/started", "inProgress") => TurnStarted,
            ("turn/completed", "completed" | "failed" | "interrupted") => TurnCompleted,
            _ => return None,
        };
        return Some(NativeDelta {
            kind,
            turn_id: bounded_id(&turn["id"])?,
            item_id: None,
            status: Some(status),
            text: None,
        });
    }
    let turn_id = bounded_id(&params["turnId"])?;
    if matches!(method, "item/started" | "item/completed") {
        let item = &params["item"];
        if item.get("turnId").is_some() || item.get("threadId").is_some() {
            return None;
        }
        let kind = match method {
            "item/started" if fields.len() == 4 && params["startedAtMs"].is_i64() => ItemStarted,
            "item/completed" if params["completedAtMs"].is_i64() => {
                let count = fields.get("contentTokenCount");
                if fields.len() != 4 + usize::from(count.is_some())
                    || count.is_some_and(|v| !v.is_null() && !v.is_u64())
                {
                    return None;
                }
                ItemCompleted
            }
            _ => return None,
        };
        return Some(NativeDelta {
            kind,
            turn_id,
            item_id: Some(bounded_id(&item["id"])?),
            status: item_status(item)?,
            text: None,
        });
    }
    let kind = match method {
        "item/agentMessage/delta" if fields.len() == 4 => AgentMessageDelta,
        "item/commandExecution/outputDelta" if fields.len() == 4 => CommandOutputDelta,
        "item/reasoning/textDelta" if fields.len() == 5 && params["contentIndex"].is_i64() => {
            ReasoningTextDelta
        }
        "item/reasoning/summaryTextDelta"
            if fields.len() == 5 && params["summaryIndex"].is_i64() =>
        {
            ReasoningSummaryDelta
        }
        _ => return None,
    };
    let text = params["delta"].as_str()?;
    if text.len() > MAX_TEXT_BYTES || text.contains('\0') {
        return None;
    }
    Some(NativeDelta {
        kind,
        turn_id,
        item_id: Some(bounded_id(&params["itemId"])?),
        text: Some(text),
        status: None,
    })
}

pub(super) fn completed_turn(value: &Value, thread: Uuid) -> Option<&Value> {
    if current(value, thread)?.kind != TimelineDeltaKind::TurnCompleted {
        return None;
    }
    Some(&value["params"]["turn"])
}

pub fn parse_delta(value: &Value, expected_thread: Uuid) -> Option<TimelineDelta> {
    let delta = current(value, expected_thread)?;
    Some(TimelineDelta {
        thread_id: expected_thread,
        turn_id: delta.turn_id.to_owned(),
        item_id: delta.item_id.map(str::to_owned),
        kind: delta.kind,
        text: delta.text.map(str::to_owned),
        status: delta.status.map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_only_matching_typed_read_events() {
        let thread = Uuid::new_v4();
        let event = json!({"method":"item/agentMessage/delta","params":{
            "threadId":thread,"turnId":"turn","itemId":"item","delta":"hello"
        }});
        let delta = parse_delta(&event, thread).unwrap();
        assert_eq!(delta.kind, TimelineDeltaKind::AgentMessageDelta);
        assert_eq!(delta.text.as_deref(), Some("hello"));
        assert_eq!(delta.item_id.as_deref(), Some("item"));
    }

    #[test]
    fn rejects_requests_wrong_scope_unknown_methods_and_unbounded_text() {
        let thread = Uuid::new_v4();
        assert!(parse_delta(
            &json!({"id":1,"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":"t","itemId":"i","delta":"x"}}),
            thread
        )
        .is_none());
        assert!(parse_delta(
            &json!({"method":"item/agentMessage/delta","params":{"threadId":Uuid::new_v4(),"turnId":"t","itemId":"i","delta":"x"}}),
            thread
        )
        .is_none());
        assert!(parse_delta(
            &json!({"method":"item/unknown","params":{"threadId":thread,"turnId":"t","itemId":"i"}}),
            thread
        )
        .is_none());
        assert!(parse_delta(
            &json!({"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":"t","itemId":"i","delta":"x".repeat(MAX_TEXT_BYTES + 1)}}),
            thread
        )
        .is_none());
    }

    #[test]
    fn rejects_sparse_item_and_turn_identity() {
        let thread = Uuid::new_v4();
        assert!(
            parse_delta(
                &json!({"method":"item/completed","params":{"threadId":thread,"item":{"id":"i"}}}),
                thread
            )
            .is_none()
        );
        assert!(
            parse_delta(
                &json!({"method":"item/started","params":{"threadId":thread,"turnId":"t"}}),
                thread
            )
            .is_none()
        );
    }

    #[test]
    fn only_current_delta_fields_can_contribute_text() {
        let thread = Uuid::new_v4();
        let mut event = json!({"method":"item/agentMessage/delta","params":{
            "threadId":thread,"turnId":"t","itemId":"i","delta":"a"
        }});
        for field in ["text", "outputDelta", "status", "item"] {
            let mut bad = event.clone();
            bad["params"][field] = json!("a");
            assert!(parse_delta(&bad, thread).is_none());
            bad["params"].as_object_mut().unwrap().remove("delta");
            assert!(parse_delta(&bad, thread).is_none());
        }
        for (method, index) in [
            ("item/reasoning/textDelta", "contentIndex"),
            ("item/reasoning/summaryTextDelta", "summaryIndex"),
        ] {
            let mut reasoning = event.clone();
            reasoning["method"] = json!(method);
            assert!(parse_delta(&reasoning, thread).is_none());
            reasoning["params"][index] = json!(0);
            assert!(parse_delta(&reasoning, thread).is_some());
        }
        event["params"]["delta"] = json!("字".repeat(MAX_TEXT_BYTES / 3));
        assert!(parse_delta(&event, thread).unwrap().status.is_none());
        event["params"]["delta"] = json!("字".repeat(MAX_TEXT_BYTES / 3 + 1));
        assert!(parse_delta(&event, thread).is_none());
    }

    #[test]
    fn lifecycle_uses_nested_ids_and_the_matching_timestamp() {
        let thread = Uuid::new_v4();
        let mut item = json!({"method":"item/completed","params":{
            "threadId":thread,"turnId":"t","completedAtMs":10,"contentTokenCount":3,
            "item":{"type":"agentMessage","id":"i","text":"private"}
        }});
        let delta = parse_delta(&item, thread).unwrap();
        assert_eq!(delta.item_id.as_deref(), Some("i"));
        assert!(delta.text.is_none());
        item["params"]["item"]["turnId"] = json!("other");
        assert!(parse_delta(&item, thread).is_none());
        item["params"]["item"]
            .as_object_mut()
            .unwrap()
            .remove("turnId");
        item["params"]
            .as_object_mut()
            .unwrap()
            .remove("contentTokenCount");
        item["method"] = json!("item/started");
        assert!(parse_delta(&item, thread).is_none());
        item["params"]
            .as_object_mut()
            .unwrap()
            .remove("completedAtMs");
        item["params"]["startedAtMs"] = json!(3);
        assert!(parse_delta(&item, thread).is_some());
    }

    #[test]
    fn reducer_keeps_a_bounded_read_only_snapshot() {
        let thread = Uuid::new_v4();
        let mut reducer = TimelineReducer::default();
        for index in 0..300 {
            let event = json!({"method":"turn/started","params":{"threadId":thread,
                "turn":{"id":format!("turn-{index}"),"items":[],"status":"inProgress"}}});
            assert!(reducer.apply(&event, thread).is_some());
        }
        assert_eq!(reducer.snapshot().len(), 256);
        assert_eq!(reducer.snapshot()[0].turn_id, "turn-44");
    }
}
