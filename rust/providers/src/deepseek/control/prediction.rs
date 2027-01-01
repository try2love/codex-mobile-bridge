//! Only a current plugin can sample independently of the native agent.
//! Its projection sequence includes events omitted from display history.
use super::{CHANGED, ControlState, INVALID, MAX_SEQUENCE, Reader, Verified};
use crate::deepseek::Detail;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) struct Source {
    seq: u64,
    input: String,
}

impl Source {
    pub(super) fn recent(detail: &Detail, latest: Option<u64>) -> Option<Self> {
        let seq = detail.session.suggestion_seq.as_u64()?;
        if seq > MAX_SEQUENCE
            || seq < latest?
            || detail.session.collaboration_mode != "default"
            || detail.session.capabilities["standaloneSuggestions"] != true
        {
            return None;
        }
        Some(Self {
            seq,
            input: recent_dialogue(&detail.records)?,
        })
    }
}

fn visible(item: &Value) -> bool {
    item.get("hidden").is_none_or(|hidden| hidden == false)
        && item["activityType"].is_null()
        && !matches!(
            item["kind"].as_str(),
            Some("context" | "tool" | "reasoning")
        )
}

// Display rows may include command output, images and internal reasoning.
// Keep only explicit text blocks of user and assistant messages.
fn recent_dialogue(records: &[Value]) -> Option<String> {
    let mut remaining = 12_000usize;
    let mut rows = Vec::new();
    'history: for record in records.iter().rev() {
        let event = &record["event"];
        let data = &event["data"];
        let message = data.get("message").unwrap_or(data);
        let role = match event["type"].as_str() {
            Some("user/message")
                if message["source"]["kind"].is_null() || message["source"]["kind"] == "user" =>
            {
                "user"
            }
            Some("assistant/message") => "assistant",
            _ => continue,
        };
        if ![record, event, data, message].into_iter().all(visible) {
            continue;
        }
        let content = &message["content"];
        let blocks = content
            .as_array()
            .map_or(std::slice::from_ref(content), Vec::as_slice);
        for block in blocks.iter().rev() {
            let text = if block["type"] == "text" && visible(block) {
                block["text"].as_str()
            } else {
                block.as_str()
            };
            let Some(text) = text else { continue };
            let start = text
                .char_indices()
                .rev()
                .nth(remaining.min(4000) - 1)
                .map_or(0, |(index, _)| index);
            let excerpt = &text[start..];
            if excerpt.trim().is_empty() {
                continue;
            }
            rows.push(json!({"role":role,"text":excerpt}));
            remaining -= excerpt.chars().count();
            if rows.len() == 8 || remaining == 0 {
                break 'history;
            }
        }
    }
    if rows.is_empty() {
        return None;
    }
    rows.reverse();
    serde_json::to_string(&rows).ok()
}

impl ControlState {
    pub fn prediction_key(&self) -> Option<[u8; 32]> {
        let source = self.prediction.as_ref()?;
        let mut hash = Sha256::new();
        hash.update(self.version);
        hash.update(source.seq.to_le_bytes());
        hash.update(source.input.as_bytes());
        Some(hash.finalize().into())
    }

    pub async fn prepare_prediction<'a>(
        &self,
        plugin: &'a Verified,
        model: &str,
        effort: &str,
        prompt: &str,
    ) -> Result<PreparedPrediction<'a>> {
        let source = self.prediction.as_ref().context(CHANGED)?;
        let parent = self.summary["model"].as_str().context(CHANGED)?;
        let selected = if model.is_empty() { parent } else { model };
        // active_models has already restricted these models to the active provider.
        let offered = self
            .models
            .iter()
            .find(|row| row["id"] == selected)
            .context(INVALID)?;
        let level = if effort.is_empty() && selected == parent {
            self.summary["effort"].as_str().unwrap_or_default()
        } else {
            effort
        };
        ensure!(
            selected.chars().count() <= 200
                && !selected
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace()),
            INVALID
        );
        if !level.is_empty() {
            ensure!(
                level.len() <= 64
                    && level.as_bytes()[0].is_ascii_alphanumeric()
                    && level
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    && offered["efforts"]
                        .as_array()
                        .is_some_and(|values| values.iter().any(|v| v == level)),
                INVALID
            );
        }
        let prompt = bridge_domain::suggestion::prompt(prompt).context(INVALID)?;
        let reader = plugin.connect().await?;
        let current = plugin.observe(&reader, &self.public_id).await?;
        ensure!(current.prediction_key() == self.prediction_key(), CHANGED);
        Ok(PreparedPrediction {
            reader,
            sid: current.sid,
            body: json!({"seq":source.seq,"parent":parent,"model":selected,
                "effort":level,"prompt":prompt,"input":source.input}),
        })
    }
}

pub struct PreparedPrediction<'a> {
    reader: Reader<'a>,
    sid: String,
    body: Value,
}

impl PreparedPrediction<'_> {
    pub async fn dispatch(self) -> Result<Option<String>> {
        self.reader.prediction(&self.sid, self.body).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialogue_keeps_only_recent_visible_text_and_counts_unicode_characters() {
        let records = json!([
            {"event":{"type":"user/message","data":{"content":"question"}}},
            {"event":{"type":"tool/result","data":{"content":"output"}}},
            {"event":{"type":"user/message","data":{"message":{"source":{"kind":"system"},"content":"context"}}}},
            {"event":{"type":"assistant/message","hidden":true,"data":{"content":"private"}}},
            {"event":{"type":"assistant/message","data":{"message":{"content":[
                {"type":"reasoning","text":"notes"},{"type":"image","text":"file"},
                {"type":"text","text":"hidden","hidden":true},{"type":"text","text":"reply"}]}}}}
        ]);
        let recent = recent_dialogue(records.as_array().unwrap()).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&recent).unwrap(),
            json!([
            {"role":"user","text":"question"},{"role":"assistant","text":"reply"}])
        );
        let text = "界".repeat(4000);
        let row = json!({"event":{"type":"assistant/message","data":{"content":format!("prefix{text}")}}});
        let bounded = recent_dialogue(&vec![row; 10]).unwrap();
        let result: Vec<Value> = serde_json::from_str(&bounded).unwrap();
        assert_eq!(result.len(), 3);
        assert!(result.iter().all(|row| row["text"] == text));
    }
}
