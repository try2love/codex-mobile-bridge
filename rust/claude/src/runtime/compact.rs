//! The CLI acknowledges stdin before it runs the built-in command. A successful
//! result alone also covers a conversation with too little history to compact.
use super::{ClaudeCliRuntime, ClaudeRuntimeStatus, Ordering, Prompt};
use crate::{
    ClaudeControlSnapshot,
    control::{Compaction, Reply},
};
use anyhow::{Result, ensure};
use serde_json::Value;
use uuid::Uuid;

pub(super) fn supported(initialization: &Value) -> bool {
    let Some(commands) = initialization["commands"].as_array() else {
        return false;
    };
    let mut matches = commands.iter().filter(|item| {
        item.as_str()
            .or_else(|| item["name"].as_str())
            .is_some_and(|name| name.trim().eq_ignore_ascii_case("compact"))
    });
    matches.next().is_some_and(|command| {
        command["name"] == "compact"
            && command["builtin"] == true
            && command["hostLineRunsOwn"] == true
    }) && matches.next().is_none()
}

impl ClaudeCliRuntime {
    pub fn supports_compact(&self) -> bool {
        self.compact_supported
    }

    pub fn can_compact(&self, snapshot: &ClaudeControlSnapshot) -> bool {
        self.compact_supported
            && self.status() == ClaudeRuntimeStatus::Idle
            && !self.settings_unconfirmed.load(Ordering::Acquire)
            && self.matches_snapshot(snapshot)
    }

    pub fn last_compaction(&self) -> Option<Compaction> {
        *self.last_compaction.borrow()
    }

    pub fn control_state(&self, snapshot: &ClaudeControlSnapshot) -> Result<Reply> {
        ensure!(
            self.matches_snapshot(snapshot),
            "Claude 会话或项目身份已变化"
        );
        Ok(Reply::State {
            state: self.status(),
            session_guard: snapshot.guard().to_owned(),
            can_rename: self.can_rename(snapshot),
            can_compact: self.can_compact(snapshot),
            last_compaction: self.last_compaction(),
        })
    }

    /// Only a pre-dispatch refusal can release an existing reservation.
    pub async fn compact_session(
        &self,
        snapshot: &ClaudeControlSnapshot,
        operation: Uuid,
    ) -> Result<bool> {
        if !self.can_compact(snapshot) {
            return Ok(false);
        }
        self.send_prompt(self.owner_generation, operation, Prompt::Compact)
            .await
    }
}

pub(super) struct Pending {
    operation: Uuid,
    echoed: bool,
    boundary: Option<Compaction>,
}

impl Pending {
    pub(super) fn new(operation: Uuid) -> Self {
        Self {
            operation,
            echoed: false,
            boundary: None,
        }
    }

    pub(super) fn observe(&mut self, event: &Value, session: Uuid) {
        if event["session_id"] != session.to_string() || !event["parent_tool_use_id"].is_null() {
            return;
        }
        // --replay-user-messages may echo the UUID *after* the boundary.
        if event["type"] == "user" && event["uuid"] == self.operation.to_string() {
            self.echoed = true;
        }
        let metadata = &event["compact_metadata"];
        if event["type"] == "system"
            && event["subtype"] == "compact_boundary"
            && metadata["trigger"] == "manual"
            && let Some(pre_tokens) = metadata["pre_tokens"].as_u64()
        {
            self.boundary = Some(Compaction {
                operation_id: self.operation,
                pre_tokens,
                post_tokens: metadata["post_tokens"].as_u64(),
            });
        }
    }

    pub(super) fn finish(self, result: &Value, session: Uuid) -> Option<Compaction> {
        if self.echoed
            && result["session_id"] == session.to_string()
            && result["subtype"] == "success"
            && result["is_error"] == false
        {
            return self.boundary;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compact_requires_one_current_builtin_and_cannot_use_a_text_prompt() {
        let builtin = json!({"name":"compact","builtin":true,"hostLineRunsOwn":true});
        assert!(supported(&json!({"commands":[builtin]})));
        for commands in [
            json!(["compact"]),
            json!([{"name":"compact","builtin":true}]),
            json!([{"name":"compact","builtin":false,"hostLineRunsOwn":true}]),
            json!([builtin,{"name":"compact"}]),
            json!([builtin, "compact"]),
        ] {
            assert!(!supported(&json!({"commands":commands})));
        }
        for text in ["/compact", "  /COMPACT  prompt", "/compact\nmore"] {
            assert!(crate::control::validate_text(text).is_err());
        }
        assert!(crate::control::validate_text("Explain /compact").is_ok());
    }

    #[test]
    fn completion_requires_matching_echo_manual_boundary_and_success() {
        let session = Uuid::new_v4();
        let operation = Uuid::new_v4();
        let boundary = json!({"type":"system","subtype":"compact_boundary","session_id":session,
            "compact_metadata":{"trigger":"manual","pre_tokens":400,"post_tokens":50}});
        let echo = json!({"type":"user","session_id":session,"uuid":operation});
        let success =
            json!({"type":"result","subtype":"success","is_error":false,"session_id":session});
        let run = |events: &[&Value], result: &Value| {
            let mut pending = Pending::new(operation);
            for event in events {
                pending.observe(event, session);
            }
            pending.finish(result, session)
        };
        assert!(run(&[&echo], &success).is_none());
        assert!(run(&[&boundary], &success).is_none());
        for (key, value) in [
            ("session_id", json!(Uuid::new_v4())),
            ("parent_tool_use_id", json!("tool")),
            (
                "compact_metadata",
                json!({"trigger":"auto","pre_tokens":400}),
            ),
            (
                "compact_metadata",
                json!({"trigger":"manual","preTokens":400}),
            ),
        ] {
            let mut bad = boundary.clone();
            bad[key] = value;
            assert!(run(&[&echo, &bad], &success).is_none());
        }
        let mut failed = success.clone();
        failed["is_error"] = json!(true);
        assert!(run(&[&boundary, &echo], &failed).is_none());
        assert_eq!(
            run(&[&boundary, &echo], &success),
            Some(Compaction {
                operation_id: operation,
                pre_tokens: 400,
                post_tokens: Some(50)
            })
        );
    }
}
