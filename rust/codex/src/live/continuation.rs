//! Explicit continuation runs on the joined thread and inherits its native settings.
use super::{LiveCodexThread, accepts_direct_input, dispatch_failure, valid_codex_turn_id};
use anyhow::{Result, ensure};
use bridge_app::{DispatchFailure, LiveSession};
use bridge_domain::{CodexOwnerIdentity, Delivery};
use regex::Regex;
use serde_json::{Value, json};
use std::{sync::LazyLock, time::Duration};
use uuid::Uuid;

fn transient_failure(error: &Value) -> bool {
    match &error["codexErrorInfo"] {
        Value::String(info) if info == "other" => {
            static UNAVAILABLE: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"(?i)\bmodel\s+is\s+temporarily\s+unavailable\b|^stream\s+disconnected\s+before\s+completion:\s*we['’]re\s+currently\s+processing\s+too\s+many\s+requests\b").unwrap()
            });
            static QUOTA: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(
                    r"(?i)\b(?:usage|quota|rate[\s_-]+limit(?:s|ed|ing)?|billing|credits?)\b",
                )
                .unwrap()
            });
            error["message"]
                .as_str()
                .is_some_and(|message| UNAVAILABLE.is_match(message) && !QUOTA.is_match(message))
        }
        Value::String(info) => matches!(
            info.as_str(),
            "serverOverloaded" | "policyCapacityUnavailable" | "internalServerError"
        ),
        Value::Object(info) if info.len() == 1 => info.iter().any(|(key, details)| {
            details.is_object()
                && matches!(
                    key.as_str(),
                    "httpConnectionFailed"
                        | "responseStreamConnectionFailed"
                        | "responseStreamDisconnected"
                        | "responseTooManyFailedAttempts"
                )
        }),
        _ => false,
    }
}

fn target(thread: &Value) -> Option<&str> {
    if !matches!(
        thread["status"]["type"].as_str(),
        Some("idle" | "systemError")
    ) || !accepts_direct_input(thread)
    {
        return None;
    }
    let turns = thread["turns"].as_array()?;
    if turns.iter().any(|turn| turn["status"] == "inProgress") {
        return None;
    }
    let last = turns.last()?;
    match last["status"].as_str()? {
        "interrupted" => (),
        "failed" if transient_failure(&last["error"]) => (),
        _ => return None,
    }
    last["id"].as_str().filter(|id| valid_codex_turn_id(id))
}

fn continuation_params(thread: Uuid, id: Uuid) -> Value {
    json!({
        "threadId":thread, "clientUserMessageId":id,
        "input":[], "turnTrigger":"resume_interrupted_task"
    })
}

impl LiveCodexThread {
    pub async fn continuation_target(&self) -> Result<Option<String>> {
        let _operation = self.operation.lock().await;
        self.checked_continuation(None).await
    }

    // A pending asynchronous question may belong to a much older turn. Only
    // walk its bounded native pages for an otherwise resumable last turn.
    async fn checked_continuation(&self, expected: Option<&str>) -> Result<Option<String>> {
        let initial = self.read_with_latest().await?;
        let Some(turn) = target(&initial) else {
            return Ok(None);
        };
        if expected.is_some_and(|id| id != turn) || !self.pending_approvals().is_empty() {
            return Ok(None);
        }
        let history = self.read_with_questions().await?;
        if target(&history) != Some(turn)
            || !crate::async_question_requests(&history).is_empty()
            || self.read_goal().await?.is_some()
        {
            return Ok(None);
        }
        let latest = self.read_with_latest().await?;
        if target(&latest) != Some(turn) || !self.pending_approvals().is_empty() {
            return Ok(None);
        }
        Ok(Some(turn.to_owned()))
    }

    pub(super) async fn dispatch_continuation(
        &self,
        expected: &CodexOwnerIdentity,
        id: Uuid,
        turn: &str,
    ) -> Result<Delivery, DispatchFailure> {
        let _operation = self.operation.lock().await;
        let preflight = async {
            ensure!(
                !id.is_nil() && expected == &self.owner,
                "Codex 会话归属已变化"
            );
            ensure!(
                self.checked_continuation(Some(turn)).await?.is_some()
                    && &self.owner().await? == expected
                    && self.pending_approvals().is_empty(),
                "原生任务已变化或正在等待确认"
            );
            Ok(())
        };
        preflight.await.map_err(DispatchFailure::NotSent)?;
        // The target is a local precondition. It is not an app-server argument.
        let reply = self
            .client
            .request(
                self.owner.proxy_generation,
                "turn/start",
                continuation_params(self.thread_id(), id),
                Duration::from_secs(30),
                None,
            )
            .await
            .map_err(dispatch_failure)?;
        let started = &reply["turn"];
        if started["status"] == "inProgress"
            && started["id"]
                .as_str()
                .is_some_and(|id| id != turn && valid_codex_turn_id(id))
        {
            Ok(Delivery::Accepted)
        } else {
            Ok(Delivery::Unknown)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_interrupted_turn_with_direct_input_can_continue() {
        let mut thread = json!({"status":{"type":"idle"}, "canAcceptDirectInput":true,
            "turns":[{"id":"previous","status":"completed"},{"id":"last","status":"interrupted"}]});
        assert_eq!(target(&thread), Some("last"));
        for status in ["active", "notLoaded", "unknown"] {
            thread["status"]["type"] = json!(status);
            assert_eq!(target(&thread), None);
        }
        thread["status"]["type"] = json!("systemError");
        assert_eq!(target(&thread), Some("last"));
        thread["status"]["activeFlags"] = json!(["waitingOnApproval"]);
        assert_eq!(target(&thread), None);
        thread["status"]["activeFlags"] = json!([]);
        thread["turns"][0]["status"] = json!("inProgress");
        assert_eq!(target(&thread), None);
        thread["turns"][0]["status"] = json!("completed");
        for denied in [json!(false), Value::Null, json!(1)] {
            thread["canAcceptDirectInput"] = denied;
            assert_eq!(target(&thread), None);
        }
        thread["canAcceptDirectInput"] = json!(true);
        thread["turns"][1]["status"] = json!("completed");
        assert_eq!(target(&thread), None);
    }

    #[test]
    fn only_native_transient_failures_are_resumable() {
        for (info, message, eligible) in [
            (json!("serverOverloaded"), "busy", true),
            (json!("policyCapacityUnavailable"), "busy", true),
            (
                json!({"responseStreamDisconnected":{"httpStatusCode":502}}),
                "lost",
                true,
            ),
            (
                json!("unauthorized"),
                "model is temporarily unavailable",
                false,
            ),
            (json!("usageLimitReached"), "busy", false),
            (json!("other"), "Model is temporarily unavailable", true),
            (
                json!("other"),
                "stream disconnected before completion: We're currently processing too many requests",
                true,
            ),
            (
                json!("other"),
                "rate-limited: model is temporarily unavailable",
                false,
            ),
            (
                json!("other"),
                "quota: Model is temporarily unavailable",
                false,
            ),
            (json!("other"), "unrecognized error", false),
        ] {
            let thread = json!({"status":{"type":"idle"}, "canAcceptDirectInput":true,
                "turns":[{"id":"last","status":"failed","error":{"codexErrorInfo":info,"message":message}}]});
            assert_eq!(target(&thread).is_some(), eligible, "{info} {message}");
        }
    }

    #[test]
    fn continuation_is_an_empty_native_turn_with_inherited_settings() {
        let thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        assert_eq!(
            continuation_params(thread, id),
            json!({"threadId":thread, "input":[],
            "turnTrigger":"resume_interrupted_task", "clientUserMessageId":id})
        );
    }
}
