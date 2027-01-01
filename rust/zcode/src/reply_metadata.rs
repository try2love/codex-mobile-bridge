use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyMetadata {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageRecord {
    pub session_id: String,
    pub turn_id: Option<String>,
    pub assistant_message_id: String,
    pub model_id: Option<String>,
    pub variant: Option<String>,
    pub status: Option<String>,
    pub completed_at: Option<i64>,
    pub attempt_index: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptMessageRow {
    pub id: String,
    pub session_id: String,
    pub sequence: i64,
    pub time_created: i64,
    pub data: Value,
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.trim().is_empty())
}

/// Extract reply model and reasoning level for requested assistant message IDs
/// using the exact priority rules of `bridge/clients/zcode/reply_metadata.py`:
/// 1. Latest completed `model_usage` row matching `(session_id, turn_id, assistant_message_id)`
///    ordered by `completed_at DESC, attempt_index DESC`.
/// 2. Assistant message `$.modelId`.
/// 3. Parent user message `coalesce($.modelSelection.modelId, $.model.modelID)`.
///    Reasoning level uses `u.variant` if present, otherwise falls back to parent user
///    `coalesce($.modelSelection.options.reasoningLevel, $.model.variant)` ONLY when
///    parent requested model equals the resolved model.
pub fn resolve_reply_models(
    session_id: &str,
    messages: &[TranscriptMessageRow],
    usage_rows: Option<&[ModelUsageRecord]>,
    assistant_ids: &[String],
) -> BTreeMap<String, ReplyMetadata> {
    let mut wanted = Vec::new();
    let mut seen = HashSet::new();
    for id in assistant_ids {
        if !id.is_empty() && seen.insert(id.as_str()) {
            wanted.push(id.as_str());
        }
    }
    if wanted.is_empty() {
        return BTreeMap::new();
    }

    let wanted_set: HashSet<&str> = wanted.iter().copied().collect();
    let by_id: HashMap<&str, &TranscriptMessageRow> = messages
        .iter()
        .filter(|row| row.session_id == session_id)
        .map(|row| (row.id.as_str(), row))
        .collect();

    let mut result = BTreeMap::new();
    for mid in wanted {
        if !wanted_set.contains(mid) {
            continue;
        }
        let Some(message) = by_id.get(mid) else {
            continue;
        };
        if message.data.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }

        let turn_id = message
            .data
            .pointer("/anchor/turnId")
            .and_then(Value::as_str);
        let reported = message.data.get("modelId").and_then(Value::as_str);

        let parent = message
            .data
            .get("parentID")
            .and_then(Value::as_str)
            .and_then(|pid| by_id.get(pid))
            .filter(|row| row.data.get("role").and_then(Value::as_str) == Some("user"));

        let requested = parent.and_then(|p| {
            p.data
                .pointer("/modelSelection/modelId")
                .and_then(Value::as_str)
                .or_else(|| p.data.pointer("/model/modelID").and_then(Value::as_str))
        });
        let requested_level = parent.and_then(|p| {
            p.data
                .pointer("/modelSelection/options/reasoningLevel")
                .and_then(Value::as_str)
                .or_else(|| p.data.pointer("/model/variant").and_then(Value::as_str))
        });

        let best_usage = usage_rows.and_then(|rows| {
            let turn_id = turn_id?;
            rows.iter()
                .filter(|u| {
                    u.session_id == session_id
                        && u.assistant_message_id == mid
                        && u.turn_id.as_deref() == Some(turn_id)
                        && u.status.as_deref() == Some("completed")
                })
                .max_by_key(|u| (u.completed_at, u.attempt_index))
        });

        let actual_model = best_usage.and_then(|u| u.model_id.as_deref());
        let actual_level = best_usage.and_then(|u| u.variant.as_deref());

        let resolved_model = non_blank(actual_model)
            .or_else(|| non_blank(reported))
            .or_else(|| non_blank(requested));

        if let Some(model) = resolved_model {
            let effort = non_blank(actual_level)
                .or_else(|| {
                    if requested == Some(model) {
                        non_blank(requested_level)
                    } else {
                        None
                    }
                })
                .map(str::to_owned);
            result.insert(
                mid.to_owned(),
                ReplyMetadata {
                    model: model.to_owned(),
                    effort,
                },
            );
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::{ModelUsageRecord, ReplyMetadata, TranscriptMessageRow, resolve_reply_models};
    use serde_json::json;

    #[test]
    fn prefers_latest_completed_usage_then_reported_then_parent_request() {
        let messages = vec![
            TranscriptMessageRow {
                id: "0".into(),
                session_id: "sess_ok".into(),
                sequence: 0,
                time_created: 0,
                data: json!({
                    "role": "user",
                    "modelSelection": {
                        "modelId": "requested",
                        "options": {"reasoningLevel": "high"}
                    }
                }),
            },
            TranscriptMessageRow {
                id: "2".into(),
                session_id: "sess_ok".into(),
                sequence: 2,
                time_created: 2,
                data: json!({
                    "role": "assistant",
                    "modelId": "previous",
                    "parentID": "0",
                    "anchor": {"turnId": "turn-a"}
                }),
            },
            TranscriptMessageRow {
                id: "3".into(),
                session_id: "sess_ok".into(),
                sequence: 3,
                time_created: 3,
                data: json!({
                    "role": "assistant",
                    "parentID": "0",
                    "anchor": {"turnId": "turn-b"}
                }),
            },
        ];

        let usage = vec![
            ModelUsageRecord {
                session_id: "sess_ok".into(),
                turn_id: Some("turn-a".into()),
                assistant_message_id: "2".into(),
                model_id: Some("older".into()),
                variant: Some("medium".into()),
                status: Some("completed".into()),
                completed_at: Some(1),
                attempt_index: Some(0),
            },
            ModelUsageRecord {
                session_id: "sess_ok".into(),
                turn_id: Some("turn-a".into()),
                assistant_message_id: "2".into(),
                model_id: Some("Flash".into()),
                variant: Some("low".into()),
                status: Some("completed".into()),
                completed_at: Some(2),
                attempt_index: Some(1),
            },
            ModelUsageRecord {
                session_id: "sess_ok".into(),
                turn_id: Some("turn-a".into()),
                assistant_message_id: "2".into(),
                model_id: Some("FailedTry".into()),
                variant: Some("xhigh".into()),
                status: Some("failed".into()),
                completed_at: Some(99),
                attempt_index: Some(9),
            },
            ModelUsageRecord {
                session_id: "sess_remote".into(),
                turn_id: Some("turn-a".into()),
                assistant_message_id: "2".into(),
                model_id: Some("other".into()),
                variant: Some("high".into()),
                status: Some("completed".into()),
                completed_at: Some(3),
                attempt_index: Some(1),
            },
        ];

        let resolved = resolve_reply_models(
            "sess_ok",
            &messages,
            Some(&usage),
            &["2".into(), "3".into(), "2".into()],
        );
        assert_eq!(
            resolved.get("2"),
            Some(&ReplyMetadata {
                model: "Flash".into(),
                effort: Some("low".into()),
            })
        );
        // Message 3 has no usage and no reported modelId, so it inherits parent user's requested + effort
        assert_eq!(
            resolved.get("3"),
            Some(&ReplyMetadata {
                model: "requested".into(),
                effort: Some("high".into()),
            })
        );

        // Without model_usage table, message 2 falls back to `previous`, and does NOT inherit
        // parent's `high` effort because `requested != previous`.
        let without_usage = resolve_reply_models("sess_ok", &messages, None, &["2".into()]);
        assert_eq!(
            without_usage.get("2"),
            Some(&ReplyMetadata {
                model: "previous".into(),
                effort: None,
            })
        );
    }
}
