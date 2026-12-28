use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

const MAX_ID_CHARS: usize = 256;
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
        && value.chars().count() <= MAX_ID_CHARS
        && !value.chars().any(char::is_control))
    .then_some(value)
}

// Native notifications may carry both flat and nested IDs. Neither overrides a conflict.
fn consistent_id<const N: usize>(fields: [Option<&Value>; N]) -> Option<String> {
    let mut fields = fields.into_iter().flatten();
    let first = bounded_id(fields.next()?)?;
    fields
        .all(|field| bounded_id(field) == Some(first))
        .then(|| first.to_owned())
}

fn thread_id(params: &Value, expected: Uuid) -> Option<Uuid> {
    let primary = params.get("threadId")?;
    let id = consistent_id([
        Some(primary),
        params.pointer("/turn/threadId"),
        params.pointer("/item/threadId"),
        params.pointer("/thread/id"),
    ])?;
    (Uuid::parse_str(&id).ok()? == expected && !expected.is_nil()).then_some(expected)
}

fn item_id(params: &Value) -> Option<String> {
    consistent_id([params.get("itemId"), params.pointer("/item/id")])
}

fn turn_id(params: &Value) -> Option<String> {
    consistent_id([
        params.get("turnId"),
        params.pointer("/turn/id"),
        params.pointer("/item/turnId"),
    ])
}

fn status(params: &Value) -> Option<String> {
    let status = params
        .get("status")
        .or_else(|| params.pointer("/turn/status"))
        .or_else(|| params.pointer("/item/status"))?;
    let status = bounded_id(status.get("type").unwrap_or(status))?;
    matches!(
        status,
        "inProgress"
            | "completed"
            | "failed"
            | "interrupted"
            | "cancelled"
            | "declined"
            | "pending"
            | "running"
            | "stopped"
            | "success"
            | "error"
    )
    .then(|| status.to_owned())
}

fn text(params: &Value) -> Option<String> {
    let value = params
        .get("delta")
        .or_else(|| params.get("text"))
        .or_else(|| params.get("outputDelta"));
    let value = value?.as_str()?;
    if value.len() > MAX_TEXT_BYTES || value.contains('\0') {
        return None;
    }
    Some(value.to_owned())
}

pub fn parse_delta(value: &Value, expected_thread: Uuid) -> Option<TimelineDelta> {
    if value.get("id").is_some() {
        return None;
    }
    let method = value.get("method")?.as_str()?;
    let params = value.get("params")?;
    let thread_id = thread_id(params, expected_thread)?;
    let (kind, needs_item, has_text) = match method {
        "turn/started" => (TimelineDeltaKind::TurnStarted, false, false),
        "turn/completed" => (TimelineDeltaKind::TurnCompleted, false, false),
        "item/started" => (TimelineDeltaKind::ItemStarted, true, false),
        "item/completed" => (TimelineDeltaKind::ItemCompleted, true, false),
        "item/agentMessage/delta" => (TimelineDeltaKind::AgentMessageDelta, true, true),
        "item/commandExecution/outputDelta" => (TimelineDeltaKind::CommandOutputDelta, true, true),
        "item/reasoning/textDelta" => (TimelineDeltaKind::ReasoningTextDelta, true, true),
        "item/reasoning/summaryTextDelta" => (TimelineDeltaKind::ReasoningSummaryDelta, true, true),
        _ => return None,
    };
    let turn_id = turn_id(params)?;
    let item_id = item_id(params);
    if needs_item && item_id.is_none() {
        return None;
    }
    let text = if has_text { Some(text(params)?) } else { None };
    Some(TimelineDelta {
        thread_id,
        turn_id,
        item_id,
        kind,
        text,
        status: status(params),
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
    fn rejects_conflicting_identity_and_limits_utf8_bytes() {
        let thread = Uuid::new_v4();
        let mut event = json!({"method":"item/agentMessage/delta","params":{
            "threadId":thread,"turnId":"t","itemId":"i","delta":"a",
            "item":{"id":"i","turnId":"t","threadId":thread,"status":"completed"}
        }});
        assert_eq!(
            parse_delta(&event, thread).unwrap().status.as_deref(),
            Some("completed")
        );
        for field in ["threadId", "turnId", "id"] {
            let mut bad = event.clone();
            bad["params"]["item"][field] = json!("other");
            assert!(parse_delta(&bad, thread).is_none());
        }
        event["params"]["status"] = json!("private arbitrary data");
        event["params"]["delta"] = json!("字".repeat(MAX_TEXT_BYTES / 3));
        assert!(parse_delta(&event, thread).unwrap().status.is_none());
        event["params"]["delta"] = json!("字".repeat(MAX_TEXT_BYTES / 3 + 1));
        assert!(parse_delta(&event, thread).is_none());
    }

    #[test]
    fn reducer_keeps_a_bounded_read_only_snapshot() {
        let thread = Uuid::new_v4();
        let mut reducer = TimelineReducer::default();
        for index in 0..300 {
            let event = json!({"method":"turn/started","params":{"threadId":thread,"turnId":format!("turn-{index}")}});
            assert!(reducer.apply(&event, thread).is_some());
        }
        assert_eq!(reducer.snapshot().len(), 256);
        assert_eq!(reducer.snapshot()[0].turn_id, "turn-44");
    }
}
