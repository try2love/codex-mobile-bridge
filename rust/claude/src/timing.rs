//! Native completion evidence for the bounded Claude history window.
use bridge_domain::claude::MAX_INSTANT_MS;
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TurnClock {
    pub start: u64,
    pub end: u64,
}

pub(super) fn primary(event: &Value) -> bool {
    event["parent_tool_use_id"].is_null()
        && [
            "isSidechain",
            "isMeta",
            "isSynthetic",
            "isSyntheticResult",
            "isCompactSummary",
            "isVirtual",
            "is_virtual",
            "truncated",
            "cut_for_size",
        ]
        .iter()
        .all(|key| event.get(key).is_none_or(|flag| flag == false))
}

pub(super) fn main_reply(event: &Value) -> bool {
    let message = &event["message"];
    event["type"] == "assistant"
        && primary(event)
        && message.get("role").is_none_or(|role| role == "assistant")
        && message["model"] != "<synthetic>"
        && [event, message].iter().all(|row| {
            row.get("isApiErrorMessage")
                .is_none_or(|flag| flag == false)
        })
}

pub(super) fn final_reply(event: &Value) -> bool {
    let message = &event["message"];
    // A block before a tool invocation is an intermediate response.
    main_reply(event)
        && (message["stop_reason"].is_null() || message["stop_reason"] == "end_turn")
        && message["content"]
            .as_array()
            .is_none_or(|blocks| blocks.last().is_some_and(|last| last["type"] == "text"))
}

fn instant_ms(value: &Value) -> Option<u64> {
    let millis = match value {
        Value::Number(number) => number.as_f64()? as u64,
        Value::String(text) if text.len() <= 40 => {
            let time = OffsetDateTime::parse(text, &Rfc3339).ok()?;
            u64::try_from(time.unix_timestamp_nanos() / 1_000_000).ok()?
        }
        _ => return None,
    };
    (1..=MAX_INSTANT_MS).contains(&millis).then_some(millis)
}

pub(super) fn clock(answer: &Value, duration: &Value, session: &str) -> Option<TurnClock> {
    let parent = answer["uuid"].as_str()?;
    if parent.trim().is_empty()
        || duration["parentUuid"] != parent
        || answer["sessionId"] != session
        || duration["sessionId"] != session
        || !primary(duration)
        || !final_reply(answer)
    {
        return None;
    }
    let end = instant_ms(&duration["timestamp"])?;
    let start = end.checked_sub(duration["durationMs"].as_u64()?)?;
    (start > 0).then_some(TurnClock { start, end })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clock_rejects_unrelated_synthetic_and_invalid_native_records() {
        let answer = json!({"type":"assistant","uuid":"a","sessionId":"s",
            "message":{"role":"assistant","content":"reply","stop_reason":"end_turn"}});
        let record = json!({"type":"system","subtype":"turn_duration","parentUuid":"a",
            "sessionId":"s","durationMs":0,"timestamp":98765});
        assert_eq!(
            clock(&answer, &record, "s"),
            Some(TurnClock {
                start: 98765,
                end: 98765
            })
        );
        for (field, value) in [
            ("parentUuid", json!("other")),
            ("sessionId", json!("other")),
            ("durationMs", json!(true)),
            ("durationMs", json!(-1)),
            ("durationMs", json!(1.5)),
            ("durationMs", json!(98765)),
            ("durationMs", json!(98766)),
            ("timestamp", json!("2026-01-01T00:00:04")),
            ("timestamp", json!(MAX_INSTANT_MS + 1)),
        ] {
            let mut invalid = record.clone();
            invalid[field] = value;
            assert_eq!(clock(&answer, &invalid, "s"), None, "{invalid}");
        }
        for key in [
            "isSynthetic",
            "isMeta",
            "isSidechain",
            "isVirtual",
            "parent_tool_use_id",
        ] {
            let mut changed = answer.clone();
            changed[key] = json!(true);
            assert_eq!(clock(&changed, &record, "s"), None);
            let mut invalid = record.clone();
            invalid[key] = json!(true);
            assert_eq!(clock(&answer, &invalid, "s"), None);
        }
        let mut nested = answer.clone();
        nested["message"]["isApiErrorMessage"] = json!(true);
        assert_eq!(clock(&nested, &record, "s"), None);
        let mut tool = answer;
        tool["message"]["stop_reason"] = json!("tool_use");
        assert_eq!(clock(&tool, &record, "s"), None);
    }
}
