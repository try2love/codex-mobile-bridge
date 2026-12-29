//! One main-loop request, measured in the native transcript. Result totals
//! include earlier turns and cannot measure the prompt currently in context.
use crate::timing;
use bridge_domain::claude::ClaudeContextUsage::{self, LastPrompt};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Reading {
    pub usage: Option<ClaudeContextUsage>,
    compacted: bool,
}

fn count(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

fn measurement(message: &Value, compacted: bool) -> Option<ClaudeContextUsage> {
    let usage = &message["usage"];
    let mut used_tokens = count(&usage["input_tokens"])?;
    for field in ["cache_creation_input_tokens", "cache_read_input_tokens"] {
        if let Some(value) = usage.get(field) {
            used_tokens = used_tokens.checked_add(count(value)?)?;
        }
    }
    let context_window = count(&usage["context_window"])
        .filter(|n| *n > 0)
        .or_else(|| count(&message["context_window"]).filter(|n| *n > 0));
    Some(LastPrompt {
        used_tokens,
        context_window,
        model: message["model"].as_str().unwrap_or_default().to_owned(),
        compacted,
    })
}

impl Reading {
    pub fn observe(&mut self, event: &Value, session: &str) {
        if event["sessionId"] != session {
            return;
        }
        match event["type"].as_str() {
            Some("system") if event["subtype"] == "compact_boundary" && timing::primary(event) => {
                self.usage = None;
                self.compacted = true;
            }
            Some("assistant") if timing::main_reply(event) => {
                self.usage = measurement(&event["message"], self.compacted);
            }
            Some("result") if timing::primary(event) => {
                if let Some(LastPrompt {
                    context_window,
                    model,
                    ..
                }) = self.usage.as_mut()
                    && !model.is_empty()
                    && let Some(capacity) =
                        count(&event["modelUsage"][model.as_str()]["contextWindow"])
                            .filter(|n| *n > 0)
                {
                    *context_window = Some(capacity);
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn main_input_and_cache_counts_expire_at_native_boundaries() {
        let mut reading = Reading::default();
        let mut main = json!({"sessionId":"s","type":"assistant","message":{"model":"chosen","usage":{
            "input_tokens":100,"cache_creation_input_tokens":7,"cache_read_input_tokens":3,"output_tokens":999}}});
        reading.observe(&main, "s");
        reading.observe(
            &json!({"sessionId":"s","type":"result","usage":{"input_tokens":999},
            "modelUsage":{"chosen":{"contextWindow":200000}}}),
            "s",
        );
        reading.observe(
            &json!({"sessionId":"s","type":"assistant","isSidechain":true}),
            "s",
        );
        let boundary = json!({"sessionId":"s","type":"system","subtype":"compact_boundary"});
        reading.observe(&boundary, "other");
        assert_eq!(
            json!(reading.usage),
            json!({"measurement":"lastPrompt","usedTokens":110,
            "contextWindow":200000,"model":"chosen","compacted":false})
        );
        reading.observe(&boundary, "s");
        assert_eq!(reading.usage, None);
        main["message"]["usage"] = json!({"input_tokens":0});
        reading.observe(&main, "s");
        assert!(matches!(
            reading.usage,
            Some(LastPrompt {
                used_tokens: 0,
                compacted: true,
                context_window: None,
                ..
            })
        ));
        main["message"]["usage"]["cache_read_input_tokens"] = json!(-1);
        reading.observe(&main, "s");
        assert_eq!(reading.usage, None);
    }
}
