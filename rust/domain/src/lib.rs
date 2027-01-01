mod access;
pub mod claude;
pub mod cli_release;
pub mod codex_modes;
pub mod recorded_edit;
pub mod subagents;
pub mod suggestion;
pub mod terminal;

pub use access::{AccessPolicyError, IpAccessPolicy, normalize_ip};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The display group and effort must still resolve to this native enum when
/// sending. A model ID can be reassigned between catalog refreshes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AntigravityModel {
    pub model: String,
    pub effort: String,
    pub native: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WslProvider {
    Codex,
    Claude,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Desktop,
    Cli,
    Ide,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryStatus {
    Ok,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryPhase {
    Discovery,
    Ssh,
    Store,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryHomeSource {
    Provided,
    Environment,
    Default,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryOrigin {
    Desktop,
    Cli,
    Ide,
    Other,
    Subagent,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryReason {
    Missing,
    Subagent,
    UnsupportedOrigin,
    Readable,
    RolloutMissing,
    RolloutOutsideHome,
    RolloutUnreadable,
    RemoteReadFailed,
    StoreReadFailed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryReadState {
    Ready,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoveryCounts {
    pub desktop: u64,
    pub cli: u64,
    pub ide: u64,
    pub other: u64,
    pub subagent: u64,
    pub visible: u64,
    pub archived: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoverySchema {
    pub originator: bool,
    pub source: bool,
    pub thread_source: bool,
    pub rollout_path: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoveryTarget {
    pub found: bool,
    pub origin: Option<DiscoveryOrigin>,
    pub archived: Option<bool>,
    pub reason: DiscoveryReason,
    pub read: DiscoveryReadState,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoveryDiagnostics {
    pub status: DiscoveryStatus,
    pub phase: DiscoveryPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home_source: Option<DiscoveryHomeSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<DiscoveryCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<DiscoverySchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<DiscoveryTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<DiscoveryReason>,
}

impl DiscoveryDiagnostics {
    pub fn unavailable(phase: DiscoveryPhase, reason: DiscoveryReason) -> Self {
        Self {
            status: DiscoveryStatus::Unavailable,
            phase,
            home_source: None,
            counts: None,
            schema: None,
            target: None,
            reason: Some(reason),
        }
    }

    pub fn completed(
        home_source: DiscoveryHomeSource,
        counts: DiscoveryCounts,
        schema: DiscoverySchema,
        target: Option<DiscoveryTarget>,
    ) -> Self {
        Self {
            status: DiscoveryStatus::Ok,
            phase: DiscoveryPhase::Discovery,
            home_source: Some(home_source),
            counts: Some(counts),
            schema: Some(schema),
            target,
            reason: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PathFlavor {
    Posix,
    Windows,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalPath {
    value: String,
    flavor: PathFlavor,
}

impl CanonicalPath {
    pub fn new(
        value: impl Into<String>,
        flavor: PathFlavor,
    ) -> Result<Self, IdentityValidationError> {
        let path = Self {
            value: value.into(),
            flavor,
        };
        path.validate()?;
        Ok(path)
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }

    pub fn flavor(&self) -> PathFlavor {
        self.flavor
    }

    pub fn validate(&self) -> Result<(), IdentityValidationError> {
        if self.value.is_empty()
            || self.value.trim() != self.value
            || self.value.chars().any(char::is_control)
        {
            return Err(IdentityValidationError("path is missing or invalid"));
        }
        let valid = match self.flavor {
            PathFlavor::Posix => valid_posix_path(&self.value),
            PathFlavor::Windows => valid_windows_path(&self.value),
        };
        if !valid {
            return Err(IdentityValidationError(
                "path is not absolute and canonical",
            ));
        }
        Ok(())
    }

    fn is_descendant_of(&self, parent: &Self) -> bool {
        if self.flavor != parent.flavor || self.value == parent.value {
            return false;
        }
        let separator = match self.flavor {
            PathFlavor::Posix => '/',
            PathFlavor::Windows => '\\',
        };
        let prefix = if parent.value.ends_with(separator) {
            parent.value.clone()
        } else {
            format!("{}{separator}", parent.value)
        };
        self.value.starts_with(&prefix)
    }
}

fn valid_posix_path(path: &str) -> bool {
    if !path.starts_with('/') || path.contains('\\') {
        return false;
    }
    if path == "/" {
        return true;
    }
    let components = path[1..].split('/');
    components
        .into_iter()
        .all(|component| !component.is_empty() && component != "." && component != "..")
}

fn valid_windows_path(path: &str) -> bool {
    if path.contains('/') {
        return false;
    }
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    if let Some(unc) = path.strip_prefix("UNC\\") {
        return valid_unc_path(unc);
    }
    if let Some(unc) = path.strip_prefix(r"\\") {
        return valid_unc_path(unc);
    }
    let bytes = path.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return false;
    }
    let remainder = &path[3..];
    remainder.is_empty()
        || remainder.split('\\').all(|component| {
            !component.is_empty()
                && component != "."
                && component != ".."
                && !component.ends_with([' ', '.'])
        })
}

fn valid_unc_path(path: &str) -> bool {
    let mut components = path.split('\\');
    let server = components.next().unwrap_or_default();
    let share = components.next().unwrap_or_default();
    !server.is_empty()
        && !share.is_empty()
        && !server.ends_with([' ', '.'])
        && !share.ends_with([' ', '.'])
        && components.all(|component| {
            !component.is_empty()
                && component != "."
                && component != ".."
                && !component.ends_with([' ', '.'])
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IdentityValidationError(pub &'static str);

impl std::fmt::Display for IdentityValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for IdentityValidationError {}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThreadProvenance {
    pub thread_id: Uuid,
    pub source: Source,
    pub provider: String,
    pub cwd: CanonicalPath,
}

impl ThreadProvenance {
    pub fn validate_for_observation(&self) -> Result<(), IdentityValidationError> {
        if self.thread_id.is_nil() {
            return Err(IdentityValidationError("thread identity is missing"));
        }
        if self.provider.trim().is_empty() || self.provider.chars().any(char::is_control) {
            return Err(IdentityValidationError(
                "thread provider is missing or invalid",
            ));
        }
        self.cwd.validate()
    }

    pub fn validate_for_attach(&self) -> Result<(), IdentityValidationError> {
        self.validate_for_observation()?;
        if !matches!(self.source, Source::Cli | Source::Ide) {
            return Err(IdentityValidationError(
                "thread provenance is not eligible for CLI attach",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DaemonProcessIdentity {
    pub pid: u32,
    pub creation_token: String,
    pub image: CanonicalPath,
    pub user_identity: String,
}

impl DaemonProcessIdentity {
    pub fn validate(&self) -> Result<(), IdentityValidationError> {
        if self.pid == 0 {
            return Err(IdentityValidationError("daemon process id is missing"));
        }
        if self.creation_token.trim().is_empty()
            || self.creation_token.chars().any(char::is_control)
        {
            return Err(IdentityValidationError(
                "daemon process creation token is missing or invalid",
            ));
        }
        self.image.validate()?;
        if self.user_identity.trim().is_empty() || self.user_identity.chars().any(char::is_control)
        {
            return Err(IdentityValidationError(
                "daemon user identity is missing or invalid",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeSocketIdentity {
    pub path: CanonicalPath,
    pub peer_pid: u32,
}
mod codex_hosted;
pub use codex_hosted::{HostedProcessIdentity, HostedRuntimeIdentity, RuntimeEndpointIdentity};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeOwnerIdentity {
    pub codex_home: CanonicalPath,
    pub selected_executable: CanonicalPath,
    pub selected_version: String,
    pub daemon: DaemonProcessIdentity,
    pub socket: RuntimeEndpointIdentity,
}

impl RuntimeOwnerIdentity {
    pub fn validate(&self) -> Result<(), IdentityValidationError> {
        self.codex_home.validate()?;
        self.selected_executable.validate()?;
        if self.selected_version.trim().is_empty()
            || self.selected_version.chars().any(char::is_control)
        {
            return Err(IdentityValidationError(
                "selected runtime version is missing or invalid",
            ));
        }
        self.daemon.validate()?;
        if self.daemon.image != self.selected_executable {
            return Err(IdentityValidationError(
                "daemon image does not match the selected runtime executable",
            ));
        }
        if let RuntimeEndpointIdentity::Native(socket) = &self.socket {
            socket.path.validate()?;
            if socket.peer_pid == 0 || socket.peer_pid != self.daemon.pid {
                return Err(IdentityValidationError(
                    "runtime socket peer does not match the daemon process",
                ));
            }
            if !socket.path.is_descendant_of(&self.codex_home) {
                return Err(IdentityValidationError(
                    "runtime socket is outside the Codex home",
                ));
            }
        } else if let RuntimeEndpointIdentity::Hosted { hosted } = &self.socket {
            hosted.validate(self)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodexOwnerIdentity {
    pub thread: ThreadProvenance,
    pub runtime: RuntimeOwnerIdentity,
    pub proxy_generation: u64,
}

impl CodexOwnerIdentity {
    pub fn validate(&self) -> Result<(), IdentityValidationError> {
        self.thread.validate_for_observation()?;
        self.runtime.validate()?;
        match (&self.thread.source, &self.runtime.socket) {
            (Source::Cli | Source::Ide, RuntimeEndpointIdentity::Native(_))
            | (Source::Desktop, RuntimeEndpointIdentity::Hosted { .. }) => {}
            _ => {
                return Err(IdentityValidationError(
                    "thread source does not match the verified runtime endpoint",
                ));
            }
        }
        if self.proxy_generation == 0 {
            return Err(IdentityValidationError(
                "proxy connection generation is missing",
            ));
        }
        Ok(())
    }

    pub fn ensure_same_owner(&self, current: &Self) -> Result<(), IdentityValidationError> {
        self.validate()?;
        current.validate()?;
        if self != current {
            return Err(IdentityValidationError("Codex session owner changed"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Session {
    pub id: Uuid,
    pub title: String,
    pub cwd: String,
    pub source: Source,
    pub model_provider: String,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionObservation {
    pub loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_generation: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_verified: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

impl SessionObservation {
    pub fn not_loaded(reason: impl Into<String>) -> Self {
        Self {
            loaded: false,
            reason: Some(reason.into()),
            thread_id: None,
            source: None,
            provider: None,
            cwd: None,
            proxy_generation: None,
            owner_verified: None,
            status: None,
        }
    }

    pub fn loaded(
        provenance: &ThreadProvenance,
        proxy_generation: u64,
        owner_verified: bool,
        status: Option<String>,
    ) -> Self {
        Self {
            loaded: true,
            reason: None,
            thread_id: Some(provenance.thread_id),
            source: Some(provenance.source),
            provider: Some(provenance.provider.clone()),
            cwd: Some(provenance.cwd.as_str().to_owned()),
            proxy_generation: Some(proxy_generation),
            owner_verified: Some(owner_verified),
            status,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    pub query: String,
    pub offset: u32,
    pub archived: bool,
    pub source: Option<Source>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub sessions: Vec<Session>,
    pub available_sources: Vec<Source>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub name: String,
    pub description: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
    pub fast_tier: Option<String>,
    pub default_service_tier: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelSource {
    Codex,
    Magpie,
    Api,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FastMode {
    pub allowed: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreationSelection {
    pub model: String,
    #[serde(
        default,
        deserialize_with = "provided_effort",
        skip_serializing_if = "Option::is_none"
    )]
    pub effort: Option<String>,
    #[serde(default)]
    pub manual_model: bool,
    #[serde(default)]
    pub manual_effort: bool,
    pub model_catalog_identity: String,
}

fn provided_effort<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    String::deserialize(de).map(Some)
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub kind: String,
    pub models: Vec<Model>,
    pub model_source: ModelSource,
    pub current_model: Option<String>,
    pub current_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_error: Option<String>,
    pub fast_mode: FastMode,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub id: String,
    pub path: String,
    pub name: String,
    pub description: String,
    pub scope: Option<String>,
    pub display_name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceReference {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size: Option<u64>,
    pub image: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadedAttachment {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub image_mime: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillCatalogCache {
    pub state: String,
    pub updated_at: u64,
    pub bucket_id: Option<String>,
    pub background_refresh: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillCatalog {
    pub kind: String,
    pub skills: Vec<Skill>,
    pub selected_skills: Vec<Skill>,
    pub errors: Vec<String>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub cache: SkillCatalogCache,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Message {
    UserMessage {
        id: String,
        content: Vec<Text>,
        #[serde(default, skip_serializing)]
        local_images: Vec<LocalImageReference>,
    },
    AgentMessage {
        id: String,
        text: String,
    },
    ReasoningMessage {
        id: String,
        text: String,
    },
    ActivityMessage {
        id: String,
        activity: Activity,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub kind: String,
    pub title: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activity_files: Vec<ActivityFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_actions: Vec<CommandAction>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityFile {
    pub path: String,
    pub added: u64,
    pub removed: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CommandAction {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub action_type: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalImageReference {
    pub path: String,
}

/// Private rollout evidence. Never accepted from, or serialized to, a helper or UI.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryImage {
    File { path: String, upload_only: bool },
    Inline { mime: Option<String>, tool: bool },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Text {
    Text { text: String },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Turn {
    pub id: String,
    pub items: Vec<Message>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub session: Session,
    pub turns: Vec<Turn>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub session: Session,
    /// Local head file identity. Appending changes the cursor epoch, reverting
    /// changes the head even when reading an inherited page of the same thread.
    #[serde(skip)]
    pub rollout_id: Option<Uuid>,
    #[serde(skip)]
    pub context_usage: Option<HistoryUsage>,
    pub rows: Vec<HistoryRow>,
    pub epoch: String,
    pub before: Option<String>,
    pub has_more: bool,
    pub reset: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryUsage {
    pub used_tokens: u64,
    pub context_window: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub key: String,
    pub id: String,
    pub turn_id: String,
    pub role: HistoryRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<HistoryPhase>,
    #[serde(default)]
    pub context: HistoryContext,
    pub text: String,
    pub version: String,
    pub order: u64,
    pub cursor: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_chars: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_hash: Option<String>,
    #[serde(skip)]
    pub images: Vec<HistoryImage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<Activity>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryPhase {
    Commentary,
    FinalAnswer,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryContext {
    /// Local evidence for a native user input, including its file prompt.
    #[serde(skip)]
    pub user_input_hash: Option<[u8; 32]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<HistoryOutcome>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryOutcome {
    Completed,
    Interrupted,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDetail {
    pub key: String,
    pub version: String,
    pub offset: usize,
    pub next: Option<usize>,
    pub text: String,
    #[serde(skip)]
    pub images: Vec<HistoryImage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_input_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_output_offset: Option<usize>,
}

/// A file chosen from an already authorized history activity, never a path.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryFileSource {
    pub cursor: String,
    pub version: String,
    pub file_index: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryFileRequest {
    pub selection: Uuid,
    pub sources: Vec<HistoryFileSource>,
    pub offset: usize,
}

impl HistoryFileRequest {
    pub const MAX_SOURCES: usize = 128;
    pub const MAX_BYTES: usize = 8 * 1024 * 1024;
    pub const CHARS: usize = 16_000;

    pub fn validate(&self) -> bool {
        !self.selection.is_nil()
            && !self.sources.is_empty()
            && self.sources.len() <= Self::MAX_SOURCES
            && self
                .sources
                .iter()
                .map(|source| source.cursor.len() + 128)
                .sum::<usize>()
                <= 56 * 1024
            && self.offset <= Self::MAX_BYTES
            && self.sources.iter().all(|source| {
                !source.cursor.is_empty()
                    && source.cursor.len() <= 1024
                    && source.version.len() == 24
                    && source
                        .version
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                    && source.file_index < 128
            })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryFilePatch {
    pub selection: Uuid,
    pub path: String,
    pub available: bool,
    pub complete_file: bool,
    pub offset: usize,
    pub next: Option<usize>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryRole {
    User,
    Assistant,
    Activity,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Owner {
    pub host: String,
    pub thread: Uuid,
    pub source: Source,
    pub provider: String,
    pub identity: String,
    pub cwd: String,
    pub runtime: String,
    pub generation: u64,
}

pub fn valid_codex_turn_id(turn_id: &str) -> bool {
    !turn_id.trim().is_empty() && turn_id.len() <= 256 && !turn_id.chars().any(char::is_control)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Rename {
        title: String,
    },
    Compact,
    Archive {
        archived: bool,
        disconnect: bool,
    },
    Organization {
        category: String,
        target_id: Option<String>,
        expected_id: Option<String>,
    },
    Delete {
        scope: Vec<Uuid>,
    },
    Send {
        text: String,
        #[serde(default, rename = "workMode", skip_serializing_if = "Option::is_none")]
        work_mode: Option<codex_modes::CollaborationMode>,
        skills: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        references: Vec<WorkspaceReference>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<UploadedAttachment>,
    },
    ContinueTask {
        turn: String,
    },
    Goal {
        change: codex_modes::GoalChange,
    },
    AnswerAsyncQuestion {
        request_id: String,
        question_ids: Vec<String>,
        answers: std::collections::BTreeMap<String, String>,
    },
    Stop {
        turn: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    Unknown,
    Accepted,
    Rejected,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> CanonicalPath {
        CanonicalPath::new(value, PathFlavor::Posix).unwrap()
    }

    #[test]
    fn generic_approval_response_is_not_a_codex_operation() {
        assert!(
            serde_json::from_value::<Operation>(serde_json::json!({
                "kind":"respond",
                "request":"approval-id",
                "accept":true
            }))
            .is_err()
        );
    }

    fn identity() -> CodexOwnerIdentity {
        let home = path("/home/user/.codex");
        let executable = path("/home/user/.codex/packages/app-server-daemon/current/bin/codex");
        CodexOwnerIdentity {
            thread: ThreadProvenance {
                thread_id: Uuid::from_u128(1),
                source: Source::Cli,
                provider: "openai".into(),
                cwd: path("/work/project"),
            },
            runtime: RuntimeOwnerIdentity {
                codex_home: home.clone(),
                selected_executable: executable.clone(),
                selected_version: "0.168.0".into(),
                daemon: DaemonProcessIdentity {
                    pid: 4321,
                    creation_token: "creation-1".into(),
                    image: executable,
                    user_identity: "sid:S-1-5-21-1000".into(),
                },
                socket: RuntimeSocketIdentity {
                    path: path("/home/user/.codex/app-server-control/app-server-control.sock"),
                    peer_pid: 4321,
                }
                .into(),
            },
            proxy_generation: 1,
        }
    }

    #[test]
    fn canonical_path_requires_absolute_normalized_components() {
        for (value, flavor) in [
            ("relative/path", PathFlavor::Posix),
            ("/work/../other", PathFlavor::Posix),
            ("/work//project", PathFlavor::Posix),
            (r"C:\work\..\other", PathFlavor::Windows),
            (r"C:\work\\project", PathFlavor::Windows),
            (r"\\server\share\folder\..", PathFlavor::Windows),
        ] {
            assert!(CanonicalPath::new(value, flavor).is_err(), "{value}");
        }
        assert!(CanonicalPath::new("/", PathFlavor::Posix).is_ok());
        assert!(CanonicalPath::new(r"C:\", PathFlavor::Windows).is_ok());
        assert!(CanonicalPath::new(r"\\?\C:\work\project", PathFlavor::Windows).is_ok());
        assert!(CanonicalPath::new(r"\\?\UNC\server\share\project", PathFlavor::Windows).is_ok());
    }

    #[test]
    fn attach_identity_rejects_missing_or_ineligible_fields() {
        let mut value = identity();
        value.thread.thread_id = Uuid::nil();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.thread.source = Source::Desktop;
        assert!(value.validate().is_err());

        let mut value = identity();
        value.thread.provider.clear();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.thread.cwd.value.clear();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.selected_version.clear();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.daemon.pid = 0;
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.daemon.creation_token.clear();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.daemon.user_identity.clear();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.socket.native_mut().unwrap().peer_pid = 0;
        assert!(value.validate().is_err());

        let mut value = identity();
        value.proxy_generation = 0;
        assert!(value.validate().is_err());
    }

    #[test]
    fn runtime_identity_requires_the_selected_home_executable_and_socket_owner() {
        let mut value = identity();
        value.runtime.daemon.image = path("/other/codex");
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.socket.native_mut().unwrap().peer_pid += 1;
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.socket.native_mut().unwrap().path = path("/other/app-server-control.sock");
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.codex_home.value = "/home/other/.codex".into();
        assert!(value.validate().is_err());

        let mut value = identity();
        value.runtime.selected_executable.value.clear();
        assert!(value.validate().is_err());
    }

    #[test]
    fn every_changed_owner_field_fails_closed() {
        let expected = identity();
        expected.validate().unwrap();

        let mutations: [fn(&mut CodexOwnerIdentity); 14] = [
            |value| value.thread.thread_id = Uuid::from_u128(2),
            |value| value.thread.source = Source::Ide,
            |value| value.thread.provider = "another-provider".into(),
            |value| value.thread.cwd = path("/work/another"),
            |value| {
                value.runtime.codex_home = path("/home/other/.codex");
                value.runtime.socket.native_mut().unwrap().path =
                    path("/home/other/.codex/app-server-control/app-server-control.sock");
            },
            |value| {
                let executable = path("/home/user/.codex/packages/next/codex");
                value.runtime.selected_executable = executable.clone();
                value.runtime.daemon.image = executable;
            },
            |value| value.runtime.selected_version = "0.169.0".into(),
            |value| {
                value.runtime.daemon.pid += 1;
                value.runtime.socket.native_mut().unwrap().peer_pid += 1;
            },
            |value| value.runtime.daemon.creation_token = "creation-2".into(),
            |value| {
                let image = path("/home/user/.codex/packages/next/codex");
                value.runtime.selected_executable = image.clone();
                value.runtime.daemon.image = image;
            },
            |value| value.runtime.daemon.user_identity = "sid:S-1-5-21-2000".into(),
            |value| {
                value.runtime.socket.native_mut().unwrap().path =
                    path("/home/user/.codex/app-server-control/another.sock");
            },
            |value| value.runtime.socket.native_mut().unwrap().peer_pid += 1,
            |value| value.proxy_generation += 1,
        ];

        for mutate in mutations {
            let mut current = expected.clone();
            mutate(&mut current);
            assert!(expected.ensure_same_owner(&current).is_err());
        }
        expected.ensure_same_owner(&expected).unwrap();
    }

    #[test]
    fn send_receipt_operation_accepts_legacy_shape_and_serializes_empty_references_away()
    -> Result<(), serde_json::Error> {
        let legacy = serde_json::json!({"kind":"send","text":"hello","skills":[]});
        let operation: Operation = serde_json::from_value(legacy.clone())?;
        assert_eq!(serde_json::to_value(operation)?, legacy);
        Ok(())
    }
}
