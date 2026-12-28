//! The native plugin's payload can contain tool arguments and conversation
//! content. Forward only identity, lifecycle fields and bounded tool previews.
use super::{Store, gateway_id, present};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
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

fn tool_preview(bytes: &[u8]) -> Option<Tool> {
    use serde_json::{Value, json};
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let call = &value["toolCall"];
    let name = call["name"].as_str()?;
    let args = call["args"].as_object()?;
    let field = |keys: &[&str]| {
        let mut fields = keys.iter().filter_map(|key| args.get(*key));
        let text = fields.next()?.as_str()?;
        (fields.next().is_none() && !text.trim().is_empty() && !text.contains('\0')).then_some(text)
    };
    let input = match name {
        "run_command" => {
            json!({"command":field(&["CommandLine","command"])?,"cwd":field(&["Cwd","cwd"])})
        }
        "write_file" | "write_to_file" => {
            json!({"path":field(&["Path","TargetFile"])?,"content":field(&["Content","CodeContent"])?})
        }
        "replace_file_content" => {
            json!({"path":field(&["Path","TargetFile"])?,"target":field(&["TargetContent"])?,"replacement":field(&["ReplacementContent"])?})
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
    #[serde(alias = "conversation_id")]
    conversation_id: Uuid,
    #[serde(alias = "transcript_path")]
    transcript_path: Option<PathBuf>,
    #[serde(alias = "artifact_directory_path")]
    artifact_directory_path: Option<PathBuf>,
    #[serde(alias = "invocation_num")]
    pub invocation_num: Option<u64>,
    #[serde(alias = "initial_num_steps")]
    pub initial_num_steps: Option<u64>,
    pub fully_idle: Option<bool>,
    pub termination_reason: Option<String>,
}

impl HookEvent {
    pub fn parse(kind: HookKind, bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 4 * 1024 * 1024);
        let payload: Payload = serde_json::from_slice(bytes)?;
        ensure!(
            payload
                .termination_reason
                .as_ref()
                .is_none_or(|s| s.len() <= 128)
        );
        let tool = if kind == HookKind::PreToolUse {
            tool_preview(bytes)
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
            && self
                .payload
                .termination_reason
                .as_deref()
                .is_some_and(|reason| {
                    reason.eq_ignore_ascii_case("model_stop")
                        || reason.eq_ignore_ascii_case("no_tool_call")
                })
    }
}

impl Store {
    pub fn hook_session(&self, hook: &HookEvent) -> Result<String> {
        let payload = &hook.payload;
        let cid = payload.conversation_id.to_string();
        ensure!(!payload.conversation_id.is_nil());
        ensure!(payload.transcript_path.is_some() || payload.artifact_directory_path.is_some());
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
        let mut input = serde_json::json!({"conversationId":Uuid::new_v4(),"invocationNum":1,
            "initialNumSteps":8,"terminationReason":"NO_TOOL_CALL","fullyIdle":true,
            "toolCall":{"args":{"secret":"private"}}});
        let event = HookEvent::parse(HookKind::Stop, &serde_json::to_vec(&input)?)?;
        assert!(event.normal_stop());
        assert!(!serde_json::to_string(&event)?.contains("private"));
        input["initial_num_steps"] = 7.into();
        assert!(HookEvent::parse(HookKind::PreInvocation, &serde_json::to_vec(&input)?).is_err());
        Ok(())
    }
}
