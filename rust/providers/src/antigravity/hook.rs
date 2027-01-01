//! The native plugin's payload can contain tool arguments and conversation
//! content. Forward only identity, lifecycle fields and bounded tool previews.
use super::{Store, gateway_id, present};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

// Windows may report the same local directory with a verbatim drive prefix
// or mixed separators. Compare normalized components before touching a path.
fn native_path(path: &std::path::Path) -> Result<PathBuf> {
    #[cfg(windows)]
    let path = {
        let text = path.to_str().context("Hook 路径无效")?.replace('/', "\\");
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    };
    ensure!(
        path.is_absolute()
            && !path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
    );
    Ok(path.to_path_buf())
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HookKind {
    SessionStart,
    PreInvocation,
    PostInvocation,
    PreToolUse,
    PostToolUse,
    Stop,
}

impl HookKind {
    pub fn native_name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::PreInvocation => "PreInvocation",
            Self::PostInvocation => "PostInvocation",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::Stop => "Stop",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HookEvent {
    pub kind: HookKind,
    #[serde(flatten)]
    pub payload: Payload,
    pub tool: Option<Tool>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub input: serde_json::Value,
}

fn tool_preview(call: &serde_json::Value) -> Option<Tool> {
    use serde_json::json;
    let name = call["name"].as_str()?;
    let args = call["args"].as_object()?;
    let field = |key: &str| {
        let text = args.get(key)?.as_str()?;
        (!text.trim().is_empty() && !text.contains('\0')).then_some(text)
    };
    let input = match name {
        "run_command" if !args.contains_key("command") && !args.contains_key("cwd") => {
            json!({"command":field("CommandLine")?,"cwd":field("Cwd")})
        }
        "write_file" if !args.contains_key("TargetFile") && !args.contains_key("CodeContent") => {
            json!({"path":field("Path")?,"content":field("Content")?})
        }
        "write_to_file" if !args.contains_key("Path") && !args.contains_key("Content") => {
            json!({"path":field("TargetFile")?,"content":field("CodeContent")?})
        }
        "replace_file_content" if !args.contains_key("Path") => {
            json!({"path":field("TargetFile")?,"target":field("TargetContent")?,"replacement":field("ReplacementContent")?})
        }
        _ => return None,
    };
    (serde_json::to_vec(&input).ok()?.len() <= 16384).then(|| Tool {
        name: name.to_owned(),
        input,
    })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payload {
    hook_event_name: String,
    conversation_id: Uuid,
    root_conversation_id: Uuid,
    transcript_path: Option<PathBuf>,
    artifact_directory_path: Option<PathBuf>,
    pub invocation_num: Option<u64>,
    pub initial_num_steps: Option<u64>,
    pub fully_idle: Option<bool>,
    pub termination_reason: Option<String>,
    execution_num: Option<u64>,
    continuation_active: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeHook {
    #[serde(flatten)]
    payload: Payload,
    tool_call: Option<serde_json::Value>,
    #[serde(flatten)]
    metadata: BTreeMap<String, serde::de::IgnoredAny>,
}

impl Payload {
    fn verify(&self, kind: HookKind) -> Result<()> {
        ensure!(self.hook_event_name == kind.native_name());
        ensure!(!self.conversation_id.is_nil() && !self.root_conversation_id.is_nil());
        ensure!(self.transcript_path.is_some() || self.artifact_directory_path.is_some());
        ensure!(
            self.termination_reason
                .as_ref()
                .is_none_or(|reason| reason.len() <= 128)
        );
        match kind {
            HookKind::PreInvocation | HookKind::PostInvocation => {
                ensure!(self.invocation_num.is_some() && self.initial_num_steps.is_some());
            }
            HookKind::Stop => {
                ensure!(self.fully_idle.is_some() && self.termination_reason.is_some());
                ensure!(self.execution_num.is_some() && self.continuation_active.is_some());
            }
            _ => (),
        }
        Ok(())
    }
}

impl HookEvent {
    pub fn parse(kind: HookKind, bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 4 * 1024 * 1024);
        let NativeHook {
            payload,
            tool_call,
            metadata,
        } = serde_json::from_slice(bytes)?;
        // Native hook fields are camelCase. A second spelling of an identity
        // or counter must not be ignored just because the first one is valid.
        ensure!(metadata.keys().all(|key| !key.contains('_')));
        payload.verify(kind)?;
        let tool = if kind == HookKind::PreToolUse {
            tool_call.as_ref().and_then(tool_preview)
        } else {
            None
        };
        Ok(Self {
            kind,
            payload,
            tool,
        })
    }

    pub fn normal_stop(&self) -> bool {
        self.kind == HookKind::Stop
            && self.payload.fully_idle == Some(true)
            && self.payload.termination_reason.as_deref() == Some("NO_TOOL_CALL")
            && self.payload.execution_num == Some(0)
            && self.payload.continuation_active == Some(false)
    }
}

impl Store {
    pub fn hook_session(&self, hook: &HookEvent) -> Result<String> {
        let payload = &hook.payload;
        let cid = payload.conversation_id.to_string();
        payload.verify(hook.kind)?;
        let transcript = payload
            .transcript_path
            .as_deref()
            .map(native_path)
            .transpose()?;
        let artifact = payload
            .artifact_directory_path
            .as_deref()
            .map(native_path)
            .transpose()?;
        for (key, root) in self.roots()? {
            let brain = native_path(&root)?.join("brain");
            let dir = brain.join(&cid);
            if artifact.as_ref().is_some_and(|path| path != &dir) {
                continue;
            }
            let logs = dir.join(".system_generated").join("logs");
            if let Some(path) = &transcript {
                if path != &logs.join("transcript.jsonl")
                    && path != &logs.join("transcript_full.jsonl")
                {
                    continue;
                }
                bridge_platform::verified_path::directory_identity(&logs)?;
                ensure!(present(path, false)?);
            } else {
                bridge_platform::verified_path::directory_identity(&dir)?;
            }
            let id = gateway_id(key, &cid);
            let session = self.target(&id)?;
            ensure!(
                session.summary["archived"] == false && session.root == root && session.cid == cid
            );
            return Ok(id);
        }
        None.context("无法核验 Hook 来源")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_hook_rejects_conflicting_counters_and_keeps_only_lifecycle_fields() -> Result<()>
    {
        let id = Uuid::new_v4();
        let mut input = serde_json::json!({"conversationId":id,"rootConversationId":id,
            "transcriptPath":"/example/transcript.jsonl", "hookEventName":"Stop", "invocationNum":1,
            "initialNumSteps":8,"terminationReason":"NO_TOOL_CALL","fullyIdle":true,
            "executionNum":0,"continuationActive":false,
            "toolCall":{"args":{"secret":"private"}}});
        let event = HookEvent::parse(HookKind::Stop, &serde_json::to_vec(&input)?)?;
        assert!(event.normal_stop());
        assert!(!serde_json::to_string(&event)?.contains("private"));
        for (field, value) in [
            ("executionNum", 1.into()),
            ("continuationActive", true.into()),
            ("terminationReason", "MODEL_STOP".into()),
            ("fullyIdle", false.into()),
        ] {
            let mut stale = input.clone();
            stale[field] = value;
            assert!(!HookEvent::parse(HookKind::Stop, &serde_json::to_vec(&stale)?)?.normal_stop());
        }
        for field in [
            "rootConversationId",
            "continuationActive",
            "executionNum",
            "fullyIdle",
        ] {
            let mut old = input.clone();
            old.as_object_mut().unwrap().remove(field);
            assert!(HookEvent::parse(HookKind::Stop, &serde_json::to_vec(&old)?).is_err());
        }
        assert!(HookEvent::parse(HookKind::PreInvocation, &serde_json::to_vec(&input)?).is_err());
        input["hookEventName"] = "PreInvocation".into();
        HookEvent::parse(HookKind::PreInvocation, &serde_json::to_vec(&input)?)?;
        for field in [
            "initial_num_steps",
            "invocation_num",
            "conversation_id",
            "transcript_path",
        ] {
            let mut mixed = input.clone();
            mixed[field] = 7.into();
            assert!(
                HookEvent::parse(HookKind::PreInvocation, &serde_json::to_vec(&mixed)?).is_err()
            );
        }
        Ok(())
    }
}
