//! The desktop and the remote owner exchange typed requests, never raw CLI frames.
use crate::{ClaudeApproval, ClaudeApprovalResponse, ClaudeModelCatalog, ClaudeRuntimeStatus};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Command {
    Preview {},
    // Sent by the host on the new session's channel, never accepted from a page.
    PreviewProject {
        source_id: String,
    },
    Create {
        operation_id: Uuid,
        profile_identity: String,
        session_guard: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selection: Option<bridge_domain::CreationSelection>,
    },
    Resume {
        operation_id: Uuid,
        profile_identity: String,
        session_guard: String,
    },
    Status {
        owner_generation: Uuid,
    },
    Models {
        owner_generation: Uuid,
        operation_id: Uuid,
    },
    Approvals {
        owner_generation: Uuid,
    },
    Send {
        owner_generation: Uuid,
        operation_id: Uuid,
        text: String,
    },
    Stop {
        owner_generation: Uuid,
        operation_id: Uuid,
    },
    Respond {
        owner_generation: Uuid,
        operation_id: Uuid,
        response: ClaudeApprovalResponse,
    },
    Close {
        owner_generation: Uuid,
    },
}

impl Command {
    pub fn generation(&self) -> Option<Uuid> {
        match self {
            Self::Preview {}
            | Self::PreviewProject { .. }
            | Self::Create { .. }
            | Self::Resume { .. } => None,
            Self::Status { owner_generation }
            | Self::Models {
                owner_generation, ..
            }
            | Self::Approvals { owner_generation }
            | Self::Send {
                owner_generation, ..
            }
            | Self::Stop {
                owner_generation, ..
            }
            | Self::Respond {
                owner_generation, ..
            }
            | Self::Close { owner_generation } => Some(*owner_generation),
        }
    }

    pub fn write(&self) -> Option<(&'static str, Uuid)> {
        match self {
            Self::Create { operation_id, .. } => Some(("create", *operation_id)),
            Self::Resume { operation_id, .. } => Some(("resume", *operation_id)),
            Self::Send { operation_id, .. } => Some(("send", *operation_id)),
            Self::Stop { operation_id, .. } => Some(("stop", *operation_id)),
            Self::Respond { operation_id, .. } => Some(("respond", *operation_id)),
            _ => None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.generation().is_none_or(|id| !id.is_nil()));
        ensure!(self.write().is_none_or(|(_, id)| !id.is_nil()));
        if let Self::Create { text, .. } | Self::Send { text, .. } = self {
            ensure!(
                !text.trim().is_empty() && text.chars().count() <= 20_000 && !text.contains('\0'),
                "Claude 消息必须是 1 至 20000 个字符的纯文本"
            );
        }
        match self {
            Self::PreviewProject { source_id } => {
                ensure!(source_id.len() <= 512 && source_id.starts_with("claude:remote-"))
            }
            Self::Create {
                profile_identity,
                session_guard,
                ..
            }
            | Self::Resume {
                profile_identity,
                session_guard,
                ..
            } => {
                for value in [profile_identity, session_guard] {
                    ensure!(crate::valid_guard(value), "Claude 身份校验信息无效");
                }
            }
            Self::Models { operation_id, .. } => ensure!(!operation_id.is_nil()),
            Self::Respond { response, .. } => {
                ensure!(serde_json::to_vec(response)?.len() <= 128 * 1024)
            }
            _ => (),
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Reply {
    Preview {
        profile_identity: String,
        session_guard: String,
        windows_directory: Option<String>,
    },
    Ready {
        owner_generation: Uuid,
    },
    State {
        state: ClaudeRuntimeStatus,
    },
    Models {
        catalog: ClaudeModelCatalog,
    },
    Approvals {
        requests: Vec<ClaudeApproval>,
    },
    Accepted {},
    Rejected {},
    Closed {},
}
