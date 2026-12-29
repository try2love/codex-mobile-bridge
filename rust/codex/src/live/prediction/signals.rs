use crate::app_server::AppServerClient;
use bridge_domain::{Source, ThreadProvenance, codex_modes::CollaborationMode};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

// Score thresholds belong to the official client. A positive or unreadable
// prompt score is inconclusive, so withhold the suggestion for that turn.
fn clear(metadata: &Value) -> Option<()> {
    let fields = metadata.as_object()?;
    for kind in ["prompt", "generation"] {
        let Some(groups) = fields.get(kind) else {
            continue;
        };
        for group in groups.as_object()?.values() {
            for output in group["outputs"].as_array()? {
                for result in output["results"].as_array()? {
                    result.as_object()?;
                    let labels = &result["labels"];
                    if !matches!(result["flagged"], Value::Null | Value::Bool(false))
                        || !(labels.is_null() || labels.as_array().is_some_and(Vec::is_empty))
                    {
                        return None;
                    }
                    let scores = &result["_modapi_scores"];
                    if kind == "prompt"
                        && !scores.is_null()
                        && !scores
                            .as_object()?
                            .values()
                            .all(|score| score.as_f64() == Some(0.0))
                    {
                        return None;
                    }
                }
            }
        }
    }
    Some(())
}

#[derive(Default)]
struct Signals {
    generation: u64,
    restricted: HashSet<String>,
    disabled: bool,
    plan: Option<bool>,
}

impl Signals {
    fn observe(&mut self, message: &Value) {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("turn/moderationMetadata") => {
                if clear(&params["metadata"]).is_some() {
                    return;
                }
                match params["turnId"].as_str() {
                    Some(id) if (1..=128).contains(&id.len()) && self.restricted.len() < 1024 => {
                        self.restricted.insert(id.to_owned());
                    }
                    _ => self.disabled = true,
                }
            }
            Some("thread/settings/updated") => {
                self.plan =
                    Some(params["threadSettings"]["collaborationMode"]["mode"] != "default");
            }
            Some(
                "turn/started"
                | "turn/completed"
                | "thread/goal/updated"
                | "thread/goal/cleared"
                | "thread/compacted"
                | "thread/reverted"
                | "serverRequest/resolved",
            ) => {}
            _ if message.get("id").is_some() => {}
            _ => return,
        }
        self.generation = self.generation.wrapping_add(1);
    }
}

#[derive(Default)]
pub(in crate::live) struct Monitor(Option<Arc<Mutex<Signals>>>);

impl Monitor {
    pub(in crate::live) fn attach(client: &AppServerClient, thread: &ThreadProvenance) -> Self {
        if thread.source != Source::Cli {
            return Self::default();
        }
        let id = thread.thread_id.to_string();
        let state = Arc::new(Mutex::new(Signals::default()));
        let observer = state.clone();
        client.observe_notifications(Box::new(move |message| {
            if message["params"]["threadId"] == id {
                observer.lock().unwrap().observe(message);
            }
        }));
        Self(Some(state))
    }

    pub(in crate::live) fn initial_mode(&self, mode: CollaborationMode) {
        if let Some(state) = &self.0 {
            state
                .lock()
                .unwrap()
                .plan
                .get_or_insert(mode == CollaborationMode::Plan);
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn revision(&self, turn: &str) -> Option<u64> {
        let state = self.0.as_ref()?.lock().ok()?;
        (!state.disabled && state.plan == Some(false) && !state.restricted.contains(turn))
            .then_some(state.generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restriction_is_sticky_and_scoped_to_the_moderated_turn() {
        let state = Arc::new(Mutex::new(Signals::default()));
        let monitor = Monitor(Some(state.clone()));
        assert!(monitor.revision("a").is_none());
        monitor.initial_mode(CollaborationMode::Default);
        let notify = |metadata: Value| {
            state.lock().unwrap().observe(&json!({
            "method":"turn/moderationMetadata","params":{"turnId":"a","metadata":metadata}}))
        };
        notify(json!({"prompt":{"p":{"outputs":[{"results":[{"_modapi_scores":{"a":0}}]}]}}}));
        assert_eq!(monitor.revision("a"), Some(0));
        notify(json!({"prompt":{"p":{"outputs":[{"results":[{"_modapi_scores":{"a":0.1}}]}]}}}));
        notify(json!({}));
        assert!(monitor.revision("a").is_none());
        assert!(monitor.revision("b").is_some());
        assert!(
            clear(&json!({"generation":{"g":{"outputs":[{"results":[{"flagged":true}]}]}}}))
                .is_none()
        );
        assert!(clear(&json!({"generation":{"g":{}}})).is_none());
        state
            .lock()
            .unwrap()
            .observe(&json!({"method":"thread/settings/updated",
            "params":{"threadSettings":{"collaborationMode":{"mode":"plan"}}}}));
        monitor.initial_mode(CollaborationMode::Default);
        assert!(monitor.revision("b").is_none());
    }
}
