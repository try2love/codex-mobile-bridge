//! Display records shared by local history and the remote read-only helper.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeModel {
    pub id: String,
    pub name: String,
    pub efforts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_effort: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeModelCatalog {
    pub models: Vec<ClaudeModel>,
    pub capabilities: ClaudeModelCapabilities,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeModelCapabilities {
    pub models: bool,
    pub manual_models: bool,
    pub manual_effort: bool,
    pub effort: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    tag = "measurement",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ClaudeContextUsage {
    LastPrompt {
        used_tokens: u32,
        context_window: Option<u32>,
        model: String,
        compacted: bool,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeSession {
    pub id: String,
    pub native_id: Uuid,
    pub provider: String,
    pub backend: String,
    pub mode: String,
    pub host: String,
    pub title: String,
    pub cwd: String,
    pub model: String,
    pub context_usage: Option<ClaudeContextUsage>,
    pub permission_mode: String,
    #[serde(default)]
    pub permission_known: bool,
    pub updated_at: f64,
    pub archived: bool,
    #[serde(default)]
    pub archive_incomplete: bool,
    pub origin: String,
    pub capabilities: ClaudeCapabilities,
    pub access: ClaudeAccess,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeCapabilities {
    pub send: bool,
    pub stop: bool,
    pub queue: bool,
    pub steer: bool,
    pub resume: bool,
    pub models: bool,
    pub permissions: bool,
    pub attachments: bool,
    pub skills: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeAccess {
    pub gateway: String,
    pub source: String,
    pub runtime: Option<String>,
    pub read_only: bool,
    pub can_send: bool,
    pub can_interrupt: bool,
    pub can_approve: bool,
    pub can_reconnect: bool,
    pub can_configure: bool,
    pub can_edit_messages: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeMessage {
    pub id: String,
    pub event_id: String,
    pub role: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_completed_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_completion_known: Option<bool>,
}

pub const MAX_INSTANT_MS: u64 = 8_640_000_000_000_000;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeTurn {
    pub turn_id: String,
    pub status: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeHistory {
    pub before: Option<String>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeList {
    pub connected: bool,
    pub read_only: bool,
    pub sessions: Vec<ClaudeSession>,
    pub complete: bool,
    pub has_more: bool,
}

impl ClaudeAccess {
    pub fn saved_cli() -> Self {
        Self {
            gateway: "rust".into(),
            source: "cli".into(),
            runtime: Some("cli".into()),
            read_only: true,
            can_send: false,
            can_interrupt: false,
            can_approve: false,
            can_reconnect: false,
            can_configure: false,
            can_edit_messages: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClaudeSyncRole {
    User,
    Assistant,
    Activity,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeSyncRow {
    pub key: String,
    pub turn: String,
    pub role: ClaudeSyncRole,
    pub text: String,
    pub timestamp: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_completed_at: Option<u64>,
    pub command: Option<String>,
    #[serde(skip)]
    pub edit: Option<crate::recorded_edit::EditEvidence>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeSyncPage {
    pub session: ClaudeSession,
    pub history: ClaudeHistory,
    #[serde(rename = "revision")]
    pub session_guard: String,
    pub rows: Vec<ClaudeSyncRow>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum ClaudeRead {
    List {},
    History {
        id: String,
        before: Option<String>,
        limit: usize,
    },
    Sync {
        id: String,
        before: Option<String>,
        limit: usize,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeSnapshot {
    pub origin: String,
    pub windows_directory: Option<String>,
    pub page: ClaudePage,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "kind",
    content = "result",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum ClaudePage {
    List(ClaudeList),
    History {
        session: Box<ClaudeSession>,
        messages: Vec<ClaudeMessage>,
        turns: Vec<ClaudeTurn>,
        history: ClaudeHistory,
    },
    Sync(Box<ClaudeSyncPage>),
    Changed,
}
