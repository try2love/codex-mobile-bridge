//! A draft belongs to the successful send that produced its last native reply.
//! Keep the text out of serialized runtime events and saved history.
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone)]
pub struct ClaudeSuggestion {
    pub reply: Uuid,
    pub id: Uuid,
    pub text: String,
}

#[derive(Default)]
pub(super) enum SuggestionState {
    #[default]
    Empty,
    Reply(Uuid),
    Completed {
        operation: Uuid,
        reply: Uuid,
    },
    Ready {
        operation: Uuid,
        draft: ClaudeSuggestion,
    },
}

impl SuggestionState {
    pub(super) fn reply(event: &Value) -> Self {
        if !crate::timing::final_reply(event) || event.get("session_id").is_none() {
            return Self::Empty;
        }
        event["uuid"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .filter(|id| !id.is_nil())
            .map(Self::Reply)
            .unwrap_or_default()
    }

    pub(super) fn finish(&mut self, event: &Value, operation: Option<Uuid>) {
        let (Self::Reply(reply), Some(operation)) = (std::mem::take(self), operation) else {
            return;
        };
        if event["is_error"] == false
            && event.get("session_id").is_some()
            && event
                .get("subtype")
                .is_none_or(|subtype| subtype == "success")
            && crate::timing::primary(event)
        {
            *self = Self::Completed { operation, reply };
        }
    }

    pub(super) fn receive(&mut self, event: &Value) -> bool {
        let Self::Completed { operation, reply } = *self else {
            return false;
        };
        if event.get("session_id").is_none() || !crate::timing::primary(event) {
            return false;
        }
        let Some(text) = event["suggestion"]
            .as_str()
            .and_then(bridge_domain::suggestion::draft)
        else {
            return false;
        };
        *self = Self::Ready {
            operation,
            draft: ClaudeSuggestion {
                reply,
                id: Uuid::new_v4(),
                text: text.to_owned(),
            },
        };
        true
    }

    pub(super) fn get(&self, expected: Uuid) -> Option<&ClaudeSuggestion> {
        match self {
            Self::Ready { operation, draft } if *operation == expected => Some(draft),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_draft_requires_a_successful_primary_reply_and_a_single_safe_line() {
        let session = Uuid::new_v4();
        let operation = Uuid::new_v4();
        let reply = Uuid::new_v4();
        let answer = json!({"type":"assistant","session_id":session,"uuid":reply,
            "message":{"role":"assistant","stop_reason":"end_turn"}});
        let result = json!({"type":"result","session_id":session,"is_error":false});
        let draft =
            json!({"type":"prompt_suggestion","session_id":session,"suggestion":"  继续检查  "});
        let mut state = SuggestionState::reply(&answer);
        assert!(!state.receive(&draft));
        state.finish(&result, Some(operation));
        for value in [
            "",
            "  /exit",
            "one\ntwo",
            "tab\t",
            "\u{202e}hidden",
            "\u{2029}line",
            &"界".repeat(501),
        ] {
            let mut bad = draft.clone();
            bad["suggestion"] = json!(value);
            assert!(!state.receive(&bad));
        }
        assert!(state.receive(&draft));
        assert!(!state.receive(&draft));
        assert!(state.get(Uuid::new_v4()).is_none());
        let ready = state.get(operation).unwrap();
        assert_eq!(ready.text, "继续检查");
        assert_eq!(ready.reply, reply);
        for (field, value) in [
            ("is_error", json!(true)),
            ("subtype", json!("error")),
            ("isSidechain", json!(true)),
        ] {
            let mut failed = result.clone();
            failed[field] = value;
            let mut state = SuggestionState::reply(&answer);
            state.finish(&failed, Some(operation));
            assert!(!state.receive(&draft));
        }
    }
}
