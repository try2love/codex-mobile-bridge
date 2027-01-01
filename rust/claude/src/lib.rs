#[cfg(windows)]
mod account;
mod approvals;
mod archive;
mod completions;
mod context;
pub mod control;
pub mod desktop;
mod runtime;
mod skills;
mod suggestion;
mod sync;
mod timing;

pub use approvals::{ClaudeApproval, ClaudeApprovalResponse};
pub use bridge_domain::claude::{ClaudeSyncPage as SyncPage, ClaudeSyncRow as SyncRow};
pub use completions::ClaudeCompletionScanner;
pub use runtime::{
    ClaudeAppliedSettings, ClaudeCliRuntime, ClaudeConnections, ClaudeImage, ClaudeLaunchModel,
    ClaudeReleaseRequest, ClaudeRuntimeEvent, ClaudeRuntimeStatus, ClaudeSessionModels,
};
pub use suggestion::ClaudeSuggestion;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use uuid::Uuid;

pub use bridge_domain::claude::{ClaudeModel, ClaudeModelCapabilities, ClaudeModelCatalog};

pub fn sanitize_model_catalog(raw: &Value) -> Result<ClaudeModelCatalog> {
    let rows = raw
        .get("models")
        .and_then(Value::as_array)
        .context("Claude CLI 未返回模型列表")?;
    let mut models = std::collections::BTreeMap::new();
    for row in rows {
        let field = |key: &str| {
            row[key]
                .as_str()
                .filter(|value| valid_model_text(value, 256))
                .context("Claude CLI 模型目录缺少当前协议字段")
        };
        let value = field("value")?;
        let resolved = field("resolvedModel")?;
        let id = if value == "default" {
            "default".to_owned()
        } else {
            resolved.to_owned()
        };
        let mut name = field("displayName")?.to_owned();
        if !name.contains(resolved) {
            name.push_str(" · ");
            name.push_str(resolved);
        }
        let supports_effort = row.get("supportsEffort").and_then(Value::as_bool);
        let efforts = if supports_effort == Some(true) {
            let mut efforts = vec!["auto".to_owned()];
            if let Some(levels) = row.get("supportedEffortLevels").and_then(Value::as_array) {
                for level in levels.iter().filter_map(Value::as_str) {
                    if matches!(level, "low" | "medium" | "high" | "xhigh" | "max")
                        && !efforts.iter().any(|item| item == level)
                    {
                        efforts.push(level.to_owned());
                    }
                }
            }
            efforts
        } else {
            Vec::new()
        };
        models.insert(
            id.clone(),
            ClaudeModel {
                id,
                name,
                efforts,
                supports_effort,
                default_effort: supports_effort.map(|_| "auto".to_owned()),
            },
        );
    }
    let models = models.into_values().collect::<Vec<_>>();
    let effort = models.iter().any(|model| !model.efforts.is_empty());
    Ok(ClaudeModelCatalog {
        models,
        capabilities: ClaudeModelCapabilities {
            models: true,
            manual_models: true,
            manual_effort: true,
            effort,
        },
    })
}

fn valid_model_text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod model_catalog_tests {
    use super::sanitize_model_catalog;
    use serde_json::json;

    #[test]
    fn model_catalog_projects_only_safe_resolved_models_and_efforts() {
        let catalog = sanitize_model_catalog(&json!({
            "models": [
                {"value":"default","displayName":"Default","resolvedModel":"claude-sonnet-4-5","supportedEffortLevels":["low","high","private"],"supportsEffort":true},
                {"value":"haiku","displayName":"Haiku","resolvedModel":"claude-haiku-4-5","supportsEffort":false},
            ],
            "accessToken":"secret",
        }))
        .unwrap();
        assert_eq!(catalog.models.len(), 2);
        let default = catalog
            .models
            .iter()
            .find(|model| model.id == "default")
            .unwrap();
        assert_eq!(default.efforts, ["auto", "low", "high"]);
        assert!(
            catalog
                .models
                .iter()
                .any(|model| model.id == "claude-haiku-4-5")
        );
        assert!(!serde_json::to_string(&catalog).unwrap().contains("secret"));
        for legacy in [
            json!({"id":"haiku","name":"Haiku","resolvedModel":"claude-haiku"}),
            json!({"value":"default","displayName":"Default"}),
            json!({"value":"bad\nvalue","displayName":"Haiku","resolvedModel":"haiku"}),
        ] {
            assert!(sanitize_model_catalog(&json!({"models":[legacy]})).is_err());
        }
    }
}

const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_LIMIT: usize = 100;
const MAX_CREATE_CONFIRM_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ClaudeCliStore {
    profile_dir: PathBuf,
    origin: String,
    #[cfg(test)]
    archive_domain: Option<String>,
}

pub use bridge_domain::claude::{
    ClaudeAccess, ClaudeCapabilities, ClaudeHistory, ClaudeList, ClaudeMessage, ClaudeSession,
    ClaudeTurn,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeDetail {
    pub connected: bool,
    pub read_only: bool,
    pub profile_identity: Option<String>,
    pub session_guard: String,
    pub session: ClaudeSession,
    pub messages: Vec<ClaudeMessage>,
    pub turns: Vec<ClaudeTurn>,
    pub history: ClaudeHistory,
    pub notice: String,
    pub capabilities: ClaudeCapabilities,
}

#[derive(Clone, Debug)]
pub struct ClaudeResumeTarget {
    pub session: ClaudeSession,
    pub profile_dir: PathBuf,
    pub executable: PathBuf,
    pub executable_identity: String,
    pub cwd: PathBuf,
    pub profile_identity: String,
    pub session_guard: String,
}

/// Passive evidence for the local workbench. The launch target stays private
/// until the caller has checked the selected revision and the native registry.
pub struct ClaudeControlSnapshot {
    target: ClaudeResumeTarget,
    custom_title: bool,
    history: fs::File,
    pub scope: [u8; 32],
    project: [u8; 32],
}

impl ClaudeControlSnapshot {
    /// A first prompt can look like a title, but does not confirm a native rename.
    pub fn custom_title(&self) -> Option<&str> {
        self.custom_title.then_some(&self.target.session.title)
    }

    pub fn executable(&self) -> &Path {
        &self.target.executable
    }

    pub fn guard(&self) -> &str {
        &self.target.session_guard
    }

    /// The selected history supplies only a verified project. Never inherit
    /// the old session's permission flags or accept a path from the caller.
    pub fn creation_project(&self) -> Result<(&Path, [u8; 32])> {
        ensure!(
            Path::new(&self.target.session.cwd).as_os_str() == self.target.cwd.as_os_str(),
            "Claude 项目目录需要重新核验"
        );
        Ok((&self.target.cwd, self.project))
    }

    pub fn verify(self, store: &ClaudeCliStore) -> Result<ClaudeResumeTarget> {
        let current = store.control_snapshot(&self.target.session.id)?;
        ensure!(
            current.scope == self.scope && current.guard() == self.guard(),
            "Claude 会话或配置已变化"
        );
        store.verify_session_registry(current.target.session.native_id, None)?;
        Ok(current.target)
    }
}

#[derive(Clone, Debug)]
pub struct ClaudeCreateTarget {
    pub native_id: Uuid,
    pub origin: String,
    pub profile_dir: PathBuf,
    pub executable: PathBuf,
    pub executable_identity: String,
    pub cwd: PathBuf,
    pub cwd_identity: String,
    pub profile_identity: String,
}

impl ClaudeCreateTarget {
    pub fn control_scope(&self, permission: &str, project: [u8; 32]) -> Result<[u8; 32]> {
        ensure!(self.model_scope()? == project, "Claude 项目配置已变化");
        control_scope(
            &gateway_id(&self.origin, self.native_id),
            permission,
            &self.profile_dir,
            project,
        )
    }

    pub fn model_scope(&self) -> Result<[u8; 32]> {
        model_scope(
            &self.profile_identity,
            &self.executable_identity,
            &self.cwd,
            &self.cwd_identity,
        )
    }
}

fn control_scope(
    session: &str,
    permission: &str,
    profile: &Path,
    project: [u8; 32],
) -> Result<[u8; 32]> {
    Ok(Sha256::digest(serde_json::to_vec(&(
        session,
        permission,
        directory_identity(profile)?,
        project,
    ))?)
    .into())
}

fn model_scope(profile: &str, executable: &str, cwd: &Path, identity: &str) -> Result<[u8; 32]> {
    let config = cwd.join(".claude");
    let project = match fs::symlink_metadata(&config) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
        Ok(metadata) => {
            ensure!(
                metadata.is_dir() && !metadata.is_symlink() && config.canonicalize()? == config,
                "Claude 项目配置目录无效"
            );
            let directory = directory_identity(&config)?;
            let settings = profile_file_identity(&config.join("settings.json"))?;
            let local = profile_file_identity(&config.join("settings.local.json"))?;
            ensure!(
                directory_identity(&config)? == directory,
                "Claude 项目配置目录已变化"
            );
            Some((directory, settings, local))
        }
    };
    ensure!(
        directory_identity(cwd)? == identity,
        "Claude 项目目录已变化"
    );
    let input = serde_json::to_vec(&(
        profile,
        executable,
        cwd,
        identity,
        project,
        env::var_os("ANTHROPIC_MODEL"),
        env::var_os("CLAUDE_CODE_EFFORT_LEVEL"),
    ))?;
    Ok(Sha256::digest(input).into())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct FileStamp {
    len: u64,
    modified_ns: u128,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inode: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Cursor {
    identity: String,
    stamp: FileStamp,
    offset: usize,
}

#[derive(Clone, Debug)]
struct SavedFile {
    path: PathBuf,
    native_id: Uuid,
    stamp: FileStamp,
    archived: bool,
}

struct HistoryWindow {
    session: ClaudeSession,
    session_guard: String,
    events: Vec<HistoryEvent>,
    history: ClaudeHistory,
}

struct HistoryEvent {
    data: Value,
    clock: Option<timing::TurnClock>,
}

#[derive(Debug)]
struct HistoryChanged;

impl std::fmt::Display for HistoryChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Claude 历史读取期间发生变化")
    }
}

impl std::error::Error for HistoryChanged {}

#[derive(Clone, Debug)]
struct FileDiscovery {
    files: Vec<SavedFile>,
    incomplete: Vec<Uuid>,
    complete: bool,
}

pub fn claude_ssh_scope(home: &Path, host_id: &str, alias: &str) -> Result<String> {
    let binding = serde_json::to_vec(&("claude-ssh", home, host_id, alias))?;
    Ok(format!("{:x}", Sha256::digest(binding)))
}

impl ClaudeCliStore {
    pub fn new(profile_dir: impl Into<PathBuf>, origin: impl Into<String>) -> Self {
        Self {
            profile_dir: profile_dir.into(),
            origin: origin.into(),
            #[cfg(test)]
            archive_domain: None,
        }
    }

    #[cfg(test)]
    fn with_archive_domain(mut self, domain: &str) -> Self {
        self.archive_domain = Some(domain.to_owned());
        self
    }

    pub fn from_environment() -> Self {
        let directory = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .or_else(|| std::env::var_os("HOME"))
                    .map(|home| PathBuf::from(home).join(".claude"))
            })
            .unwrap_or_else(|| PathBuf::from(".claude"));
        Self::new(directory, "local")
    }

    pub fn profile_dir(&self) -> &Path {
        &self.profile_dir
    }

    pub fn available(&self) -> bool {
        self.profile_dir.join("projects").is_dir()
    }

    pub fn session_uuid(&self, id: &str) -> Option<Uuid> {
        let uuid = native_id(&self.origin, id)?;
        (!uuid.is_nil() && gateway_id(&self.origin, uuid) == id).then_some(uuid)
    }

    pub fn session_id(&self, native: Uuid) -> Option<String> {
        (!native.is_nil()).then(|| gateway_id(&self.origin, native))
    }

    /// One metadata pass for all history subscriptions in the selected profile.
    pub fn history_revisions(&self) -> Result<(u64, BTreeMap<Uuid, u64>)> {
        fn revision(value: impl Serialize) -> Result<u64> {
            let hash = Sha256::digest(serde_json::to_vec(&value)?);
            Ok(u64::from_le_bytes(hash[..8].try_into().unwrap()))
        }
        let mut discovery = self.files()?;
        let mut sessions = BTreeMap::new();
        for file in discovery.files {
            let stamp = revision((&file.stamp, file.archived, file.path.to_string_lossy()))?;
            ensure!(
                sessions.insert(file.native_id, stamp).is_none(),
                "Claude 会话 ID 不唯一"
            );
        }
        discovery.incomplete.sort_unstable();
        let list = revision((&sessions, discovery.incomplete, discovery.complete))?;
        Ok((list, sessions))
    }

    pub fn list(&self) -> Result<ClaudeList> {
        let mut discovery = self.files()?;
        discovery
            .files
            .sort_by_key(|file| std::cmp::Reverse(file.stamp.modified_ns));
        let mut sessions = Vec::new();
        let mut incomplete = discovery.incomplete;
        let mut complete = discovery.complete;
        for file in discovery.files {
            match self.read_summary(&file) {
                Ok(session) => sessions.push(session),
                Err(_) if file.archived => {
                    complete = false;
                    incomplete.push(file.native_id);
                }
                Err(_) => {}
            }
        }
        incomplete.sort_unstable();
        incomplete.dedup();
        sessions.extend(
            incomplete
                .into_iter()
                .map(|native_id| self.incomplete_session(native_id)),
        );
        Ok(ClaudeList {
            connected: self.available(),
            read_only: true,
            sessions,
            complete,
            has_more: false,
        })
    }

    pub fn detail(&self, id: &str, before: Option<&str>, limit: usize) -> Result<ClaudeDetail> {
        let mut detail = self.saved_history(id, before, limit)?;
        let session = &mut detail.session;
        detail.profile_identity = self.profile_identity().ok();
        session.capabilities.resume = detail.profile_identity.is_some()
            && !session.archived
            && !session.archive_incomplete
            && session.permission_known
            && Path::new(&session.cwd).is_dir()
            && find_cli_executable().is_ok();
        detail.capabilities = session.capabilities.clone();
        Ok(detail)
    }

    pub fn saved_history(
        &self,
        id: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<ClaudeDetail> {
        let window = self.history_window(id, before, limit, false)?;
        Ok(ClaudeDetail {
            connected: true,
            read_only: true,
            profile_identity: None,
            session_guard: window.session_guard,
            capabilities: window.session.capabilities.clone(),
            session: window.session,
            messages: transcript(&window.events),
            turns: turns(&window.events),
            history: window.history,
            notice: String::new(),
        })
    }

    fn history_window(
        &self,
        id: &str,
        before: Option<&str>,
        limit: usize,
        whole_turns: bool,
    ) -> Result<HistoryWindow> {
        ensure!((1..=MAX_LIMIT).contains(&limit), "Claude 历史分页大小无效");
        let file = self.resolve(id)?;
        let input = self.open_saved(&file)?;
        self.read_window(&file, input, before, limit, whole_turns)
    }

    fn read_window(
        &self,
        file: &SavedFile,
        mut input: fs::File,
        before: Option<&str>,
        limit: usize,
        whole_turns: bool,
    ) -> Result<HistoryWindow> {
        self.read_consistent(file, &mut input, before.is_none(), |file, input| {
            let (session, _) = self.read_summary_from(file, input)?;
            let (events, before, has_more) =
                self.read_page(file, input, before, limit, whole_turns)?;
            Ok(HistoryWindow {
                session_guard: self.session_guard(file, &session)?,
                session,
                events,
                history: ClaudeHistory { before, has_more },
            })
        })
    }

    fn read_consistent<T>(
        &self,
        file: &SavedFile,
        input: &mut fs::File,
        latest: bool,
        read: impl Fn(&SavedFile, &mut fs::File) -> Result<T>,
    ) -> Result<T> {
        use bridge_platform::verified_path::file_identity_from_handle;
        use std::io::Seek;

        match read(file, input) {
            Err(error) if !file.archived && latest && error.is::<HistoryChanged>() => {}
            result => return result,
        }

        // A live CLI can append its last event while closing. Pin the original
        // handle across discovery so a replacement cannot supply the retry.
        let current = self.resolve(&gateway_id(&self.origin, file.native_id))?;
        ensure!(
            !current.archived && current.path == file.path && current.stamp.len > file.stamp.len,
            HistoryChanged
        );
        let reopened = self.open_saved(&current)?;
        ensure!(
            file_identity_from_handle(input, &input.metadata()?)?
                == file_identity_from_handle(&reopened, &reopened.metadata()?)?,
            HistoryChanged
        );
        input.rewind()?;
        read(&current, input)
    }

    /// Only projects with a current local history can be offered by a Gateway.
    /// A path in an old transcript must not be redirected to another directory.
    pub fn known_creation_projects(&self) -> Result<Vec<(PathBuf, String)>> {
        ensure!(self.origin == "local", "仅支持本机 Claude 项目");
        let mut discovery = self.files()?;
        let mut counts = BTreeMap::new();
        for file in &discovery.files {
            *counts.entry(file.native_id).or_insert(0) += 1;
        }
        discovery
            .files
            .sort_by_key(|file| std::cmp::Reverse(file.stamp.modified_ns));
        let mut seen = HashSet::new();
        let mut projects = Vec::new();
        for file in discovery.files {
            if file.archived
                || counts[&file.native_id] != 1
                || discovery.incomplete.contains(&file.native_id)
            {
                continue;
            }
            let Ok(session) = self.read_summary(&file) else {
                continue;
            };
            if !session.permission_known {
                continue;
            }
            let cwd = PathBuf::from(session.cwd);
            if !cwd.is_absolute()
                || !seen.insert(cwd.clone())
                || cwd.canonicalize().ok().as_ref() != Some(&cwd)
            {
                continue;
            }
            if let Ok(identity) = directory_identity(&cwd) {
                projects.push((cwd, identity));
            }
        }
        Ok(projects)
    }

    pub fn prepare_create_target(&self, native_id: Uuid, cwd: &Path) -> Result<ClaudeCreateTarget> {
        ensure!(!native_id.is_nil(), "Claude session UUID is invalid");
        let profile_dir = self
            .profile_dir
            .canonicalize()
            .context("selected Claude profile is unavailable")?;
        ensure!(profile_dir.is_dir(), "selected Claude profile is invalid");
        let cwd = cwd
            .canonicalize()
            .context("Claude project directory is unavailable")?;
        ensure!(cwd.is_dir(), "Claude project directory is invalid");
        let cwd_identity = directory_identity(&cwd)?;
        let executable = find_cli_executable()?;
        let executable_identity = executable_identity(&executable)?;
        let profile_identity = self.profile_identity()?;
        // A completed request already has history and may still own a live CLI.
        // Check exclusivity only after the caller reserves a *new* receipt.
        Ok(ClaudeCreateTarget {
            native_id,
            origin: self.origin.clone(),
            profile_dir,
            executable,
            executable_identity,
            cwd,
            cwd_identity,
            profile_identity,
        })
    }

    pub fn verify_create_target(&self, target: &ClaudeCreateTarget) -> Result<()> {
        self.verify_create_identity(target)?;
        self.verify_session_registry(target.native_id, None)
    }

    pub fn verify_create_identity(&self, target: &ClaudeCreateTarget) -> Result<()> {
        ensure!(!target.native_id.is_nil(), "Claude session UUID is invalid");
        ensure!(
            target.origin == self.origin,
            "Claude creation origin changed"
        );
        ensure!(
            directory_identity(&self.profile_dir)? == directory_identity(&target.profile_dir)?,
            "Claude profile directory changed"
        );
        ensure!(
            self.profile_identity()? == target.profile_identity,
            "Claude profile or account identity changed"
        );
        ensure!(
            target.cwd.is_dir() && directory_identity(&target.cwd)? == target.cwd_identity,
            "Claude project directory changed"
        );
        let executable = find_cli_executable()?;
        ensure!(
            executable == target.executable
                && executable_identity(&target.executable)? == target.executable_identity,
            "selected Claude CLI executable changed"
        );
        ensure!(
            !self
                .files()?
                .files
                .iter()
                .any(|file| file.native_id == target.native_id),
            "Claude session UUID already exists"
        );
        Ok(())
    }

    /// Both hosts must finish the identity and settings checks before the
    /// first user frame can be issued to a newly registered process.
    pub async fn launch_verified_creation(
        &self,
        target: &ClaudeCreateTarget,
        selection: Option<ClaudeLaunchModel>,
    ) -> Result<ClaudeCliRuntime> {
        self.launch_verified_creation_with_files(target, selection, None)
            .await
    }

    pub async fn launch_verified_creation_with_files(
        &self,
        target: &ClaudeCreateTarget,
        selection: Option<ClaudeLaunchModel>,
        files: Option<&Path>,
    ) -> Result<ClaudeCliRuntime> {
        tokio::task::spawn_blocking({
            let store = self.clone();
            let target = target.clone();
            move || store.verify_create_target(&target)
        })
        .await??;
        let scope = selection.as_ref().map(|model| model.scope);
        let mut runtime =
            ClaudeCliRuntime::create_with_files(target.clone(), selection, files).await?;
        let checked = tokio::task::spawn_blocking({
            let store = self.clone();
            let target = target.clone();
            move || {
                store.verify_create_identity(&target)?;
                if let Some(scope) = scope {
                    ensure!(target.model_scope()? == scope, "Claude 项目配置已变化");
                }
                Ok::<_, anyhow::Error>(())
            }
        })
        .await?;
        if let Err(error) = checked {
            let _ = runtime.close().await;
            return Err(error).context("Claude 身份发生变化，未发送首条消息");
        }
        Ok(runtime)
    }

    /// Only the local transcript read can be retried after dispatch.
    pub async fn wait_for_created_message(
        &self,
        target: &ClaudeCreateTarget,
        message_uuid: Uuid,
    ) -> Option<ClaudeDetail> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let store = self.clone();
            let target = target.clone();
            match tokio::task::spawn_blocking(move || {
                store.confirm_created_message(&target, message_uuid)
            })
            .await
            {
                Ok(Ok(Some(detail))) => break Some(detail),
                Ok(Ok(None)) => {}
                Ok(Err(_)) | Err(_) => break None,
            }
            if tokio::time::Instant::now() >= deadline {
                break None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    pub fn confirm_created_message(
        &self,
        target: &ClaudeCreateTarget,
        message_uuid: Uuid,
    ) -> Result<Option<ClaudeDetail>> {
        // A CLI may append the first response while we read its user event.
        // Only retry the read, with a fresh file stamp and all identity checks.
        match self.read_created_message(target, message_uuid) {
            Err(error) if error.is::<HistoryChanged>() => Ok(None),
            result => result,
        }
    }

    fn read_created_message(
        &self,
        target: &ClaudeCreateTarget,
        message_uuid: Uuid,
    ) -> Result<Option<ClaudeDetail>> {
        ensure!(!message_uuid.is_nil(), "Claude message UUID is invalid");
        ensure!(
            target.origin == self.origin
                && directory_identity(&self.profile_dir)?
                    == directory_identity(&target.profile_dir)?
                && self.profile_identity()? == target.profile_identity
                && directory_identity(&target.cwd)? == target.cwd_identity,
            "Claude profile or account identity changed"
        );
        let id = gateway_id(&target.origin, target.native_id);
        let Some(file) = self
            .files()?
            .files
            .into_iter()
            .find(|file| file.native_id == target.native_id && !file.archived)
        else {
            return Ok(None);
        };
        let mut input = BufReader::new(self.open_saved(&file)?);
        let mut line = Vec::new();
        let mut consumed = 0u64;
        let mut found = false;
        let message_id = message_uuid.to_string();
        while let Some(line_size) = read_bounded_line(&mut input, &mut line, MAX_PAGE_BYTES)? {
            consumed = consumed.saturating_add(line_size as u64);
            ensure!(
                consumed <= MAX_CREATE_CONFIRM_BYTES,
                "Claude transcript is too large to confirm creation"
            );
            if line_size <= MAX_PAGE_BYTES
                && let Ok(event) = serde_json::from_slice::<Value>(&line)
                && event.get("type").and_then(Value::as_str) == Some("user")
                && event.get("uuid").and_then(Value::as_str) == Some(message_id.as_str())
                && event.get("isSynthetic").and_then(Value::as_bool) != Some(true)
                && event.get("isMeta").and_then(Value::as_bool) != Some(true)
                && event.get("isSidechain").and_then(Value::as_bool) != Some(true)
            {
                let cwd = event["cwd"]
                    .as_str()
                    .context("Claude user message lacks a project")?;
                ensure!(
                    event
                        .get("sessionId")
                        .is_none_or(|value| value == &target.native_id.to_string())
                        && Path::new(cwd).is_absolute()
                        && directory_identity(Path::new(cwd))? == target.cwd_identity,
                    "Claude user message belongs to another session or project"
                );
                found = true;
                break;
            }
        }
        self.confirm_unchanged(&file, input.get_ref())?;
        if !found {
            return Ok(None);
        }
        let detail = self.detail(&id, None, MAX_LIMIT)?;
        self.confirm_unchanged(&file, input.get_ref())?;
        ensure!(
            detail.profile_identity.as_deref() == Some(target.profile_identity.as_str())
                && detail.session.native_id == target.native_id
                && directory_identity(Path::new(&detail.session.cwd))? == target.cwd_identity
                && directory_identity(&target.cwd)? == target.cwd_identity,
            "Claude profile or session identity changed during creation confirmation"
        );
        Ok(Some(detail))
    }

    pub fn created_detail(&self, target: &ClaudeCreateTarget) -> Result<Option<ClaudeDetail>> {
        ensure!(
            target.origin == self.origin
                && directory_identity(&self.profile_dir)?
                    == directory_identity(&target.profile_dir)?
                && self.profile_identity()? == target.profile_identity
                && directory_identity(&target.cwd)? == target.cwd_identity,
            "Claude profile or account identity changed"
        );
        let id = gateway_id(&target.origin, target.native_id);
        let present = self
            .files()?
            .files
            .iter()
            .any(|file| file.native_id == target.native_id && !file.archived);
        if !present {
            return Ok(None);
        }
        let detail = self.detail(&id, None, MAX_LIMIT)?;
        ensure!(
            detail.profile_identity.as_deref() == Some(target.profile_identity.as_str())
                && detail.session.native_id == target.native_id
                && directory_identity(Path::new(&detail.session.cwd))? == target.cwd_identity
                && directory_identity(&target.cwd)? == target.cwd_identity,
            "Claude profile or session identity changed during creation"
        );
        Ok(Some(detail))
    }

    fn active_files(&self) -> Result<Vec<SavedFile>> {
        let root = self.profile_dir.join("projects");
        let mut result = Vec::new();
        if root.is_dir() {
            ensure!(
                !root.symlink_metadata()?.is_symlink(),
                "Claude 项目目录不能是符号链接"
            );
            for project in fs::read_dir(root)? {
                let project = project?;
                let path = project.path();
                let metadata = fs::symlink_metadata(&path)?;
                if !metadata.is_dir() || metadata.file_type().is_symlink() {
                    continue;
                }
                for entry in fs::read_dir(path)? {
                    let entry = entry?;
                    let path = entry.path();
                    let metadata = fs::symlink_metadata(&path)?;
                    if metadata.file_type().is_symlink() || !metadata.is_file() {
                        continue;
                    }
                    if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                        continue;
                    }
                    let Some(native_id) = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .and_then(|stem| Uuid::parse_str(stem).ok())
                    else {
                        continue;
                    };
                    result.push(SavedFile {
                        stamp: stamp(&path)?,
                        path,
                        native_id,
                        archived: false,
                    });
                }
            }
        }
        Ok(result)
    }

    fn files(&self) -> Result<FileDiscovery> {
        let mut result = self.active_files()?;
        let active = result
            .iter()
            .map(|file| file.native_id)
            .collect::<HashSet<_>>();
        #[cfg(test)]
        let archives = self.archive_domain.as_ref().map_or_else(
            || archive::discover(&self.profile_dir, &active),
            |domain| {
                archive::discover_with_domain(&self.profile_dir, &active, Some(domain.clone()))
            },
        );
        #[cfg(not(test))]
        let archives = archive::discover(&self.profile_dir, &active);
        for file in archives.files {
            result.push(SavedFile {
                path: self
                    .profile_dir
                    .join("bridge-archives")
                    .join(file.native_id.to_string())
                    .join(format!("{}.jsonl", file.native_id)),
                native_id: file.native_id,
                stamp: file.stamp,
                archived: true,
            });
        }
        Ok(FileDiscovery {
            files: result,
            incomplete: archives.incomplete,
            complete: archives.complete,
        })
    }

    fn resolve(&self, id: &str) -> Result<SavedFile> {
        let files = self.files()?.files;
        let native_id = native_id(&self.origin, id);
        let mut candidates = files.into_iter().filter(|file| {
            native_id == Some(file.native_id) || gateway_id(&self.origin, file.native_id) == id
        });
        let file = candidates.next().context("找不到 Claude Code 会话")?;
        ensure!(candidates.next().is_none(), "Claude 会话 ID 不唯一");
        Ok(file)
    }

    pub fn verify_notification_session(&self, id: &str) -> Result<()> {
        ensure!(self.session_uuid(id).is_some(), "Claude 会话标识无效");
        let file = self.resolve(id)?;
        let input = self.open_saved(&file)?;
        self.confirm_unchanged(&file, &input)
    }

    fn read_summary(&self, file: &SavedFile) -> Result<ClaudeSession> {
        let input = self.open_saved(file)?;
        self.read_summary_from(file, &input)
            .map(|(session, _)| session)
    }

    fn read_summary_from(
        &self,
        file: &SavedFile,
        input: &fs::File,
    ) -> Result<(ClaudeSession, bool)> {
        let mut input = BufReader::new(input);
        let mut line = Vec::new();
        let mut title = None;
        let mut custom_title = false;
        let mut context = context::Reading::default();
        let mut cwd = None;
        let mut model = None;
        let mut permission = None;
        let mut user_permission = None;
        let native = file.native_id.to_string();
        while let Some(line_size) = read_bounded_line(&mut input, &mut line, MAX_PAGE_BYTES)? {
            if line_size > MAX_PAGE_BYTES {
                continue;
            }
            let Ok(event) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let Some(object) = event.as_object() else {
                continue;
            };
            let kind = object
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if matches!(kind, "user" | "assistant" | "mode") {
                ensure!(
                    object
                        .get("sessionId")
                        .is_none_or(|id| id == native.as_str()),
                    "Claude 会话标识变化"
                );
            }
            if kind == "custom-title"
                && object.get("sessionId").and_then(Value::as_str) == Some(native.as_str())
                && let Some(value) = object
                    .get("customTitle")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
            {
                title = Some(value.trim().to_owned());
                custom_title = true;
            }
            let primary = object.get("isSidechain").and_then(Value::as_bool) != Some(true);
            context.observe(&event, &native);
            if primary
                && matches!(kind, "user" | "assistant")
                && let Some(value) = object
                    .get("cwd")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
            {
                cwd = Some(value.to_owned());
            }
            if primary
                && kind == "assistant"
                && let Some(value) = event
                    .pointer("/message/model")
                    .and_then(Value::as_str)
                    .filter(|value| *value != "<synthetic>")
            {
                model = Some(value.to_owned());
            }
            // Claude Code also writes {type:"mode",mode:"normal"} on exit.
            // That marker contains no permission decision. Preserve the last
            // explicit evidence and keep unknown permission modes fail-closed.
            if primary && kind == "mode" {
                let mode = object
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if mode != "normal" {
                    permission = Some(mode.to_owned());
                }
            }
            if primary
                && kind == "user"
                && let Some(mode) = object.get("permissionMode")
            {
                user_permission = Some(mode.as_str().unwrap_or_default().to_owned());
            }
            if title.is_none()
                && kind == "user"
                && !object
                    .get("isMeta")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                && !object
                    .get("isSynthetic")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                && !object
                    .get("isSidechain")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                && let Some(text) = event_text(&event)
            {
                title = text
                    .lines()
                    .next()
                    .map(|line| line.trim().chars().take(120).collect::<String>())
                    .filter(|line| !line.is_empty());
            }
        }
        self.confirm_unchanged(file, input.get_ref())?;
        let cwd = cwd.context("Claude 会话缺少工作目录")?;
        let title = title.unwrap_or_else(|| "Claude Code 会话".into());
        let permission = permission.or(user_permission);
        let permission_known = permission.as_deref().is_some_and(known_permission_mode);
        let permission_mode = permission.unwrap_or_else(|| "default".into());
        Ok((
            ClaudeSession {
                id: gateway_id(&self.origin, file.native_id),
                native_id: file.native_id,
                provider: "claude".into(),
                backend: "cli".into(),
                mode: "cli".into(),
                host: "local".into(),
                title,
                cwd,
                model: model.unwrap_or_default(),
                context_usage: context.usage,
                permission_mode,
                permission_known,
                updated_at: file.stamp.modified_ns as f64 / 1_000_000_000.0,
                archived: file.archived,
                archive_incomplete: false,
                origin: self.origin.clone(),
                capabilities: ClaudeCapabilities::default(),
                access: ClaudeAccess::saved_cli(),
            },
            custom_title,
        ))
    }

    fn profile_identity(&self) -> Result<String> {
        const AUTH_ENVIRONMENT_KEYS: [&str; 11] = [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_CUSTOM_HEADERS",
            "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
            "CLAUDE_CODE_USE_ANTHROPIC_AWS",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_FOUNDRY",
            "CLAUDE_CODE_USE_MANTLE",
            "CLAUDE_CODE_USE_VERTEX",
        ];
        let profile = self.profile_dir.canonicalize()?;
        let settings = profile_file_identity(&profile.join("settings.json"))?;
        let credentials = profile_file_identity(&profile.join(".credentials.json"))?;
        let environment = AUTH_ENVIRONMENT_KEYS
            .iter()
            .map(|key| {
                (
                    *key,
                    env::var_os(key).map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect::<Vec<_>>();
        let has_environment_auth = [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|value| !value.is_empty()));
        ensure!(
            credentials.is_some()
                || has_environment_auth
                || settings_has_auth_environment(&profile.join("settings.json"))?,
            "无法核验 Claude 认证身份，恢复会话已禁用"
        );
        let identity = serde_json::to_vec(&(profile, settings, credentials, environment))?;
        Ok(format!("{:x}", Sha256::digest(identity)))
    }

    fn session_guard(&self, file: &SavedFile, session: &ClaudeSession) -> Result<String> {
        let identity = serde_json::to_vec(&(
            file.native_id,
            &file.stamp,
            &session.cwd,
            &session.model,
            &session.permission_mode,
            session.permission_known,
            session.archived,
            session.archive_incomplete,
        ))?;
        Ok(format!("{:x}", Sha256::digest(identity)))
    }

    pub fn verify_resume_target(
        &self,
        id: &str,
        expected_profile_identity: &str,
        expected_session_guard: &str,
    ) -> Result<ClaudeResumeTarget> {
        ensure!(
            valid_guard(expected_profile_identity),
            "Claude profile identity is invalid"
        );
        ensure!(
            valid_guard(expected_session_guard),
            "Claude session guard is invalid"
        );
        let (target, _, _) = self.read_resume_target(id)?;
        ensure!(
            target.profile_identity == expected_profile_identity,
            "Claude profile 或账号配置已变化，请重新读取历史"
        );
        ensure!(
            target.session_guard == expected_session_guard,
            "Claude 会话历史已变化，请重新读取详情"
        );
        self.verify_session_registry(target.session.native_id, None)?;
        Ok(target)
    }

    pub fn control_snapshot(&self, id: &str) -> Result<ClaudeControlSnapshot> {
        let (target, custom_title, history) = self.read_resume_target(id)?;
        let project = model_scope(
            &target.profile_identity,
            &target.executable_identity,
            &target.cwd,
            &directory_identity(&target.cwd)?,
        )?;
        let scope = control_scope(
            &target.session.id,
            &target.session.permission_mode,
            &target.profile_dir,
            project,
        )?;
        Ok(ClaudeControlSnapshot {
            target,
            custom_title,
            history,
            scope,
            project,
        })
    }

    fn control_summary(
        &self,
        file: &SavedFile,
        input: &mut fs::File,
    ) -> Result<(ClaudeSession, bool, String)> {
        self.read_consistent(file, input, true, |current, input| {
            let (session, custom_title) = self.read_summary_from(current, input)?;
            let guard = self.session_guard(current, &session)?;
            Ok((session, custom_title, guard))
        })
    }

    fn read_resume_target(&self, id: &str) -> Result<(ClaudeResumeTarget, bool, fs::File)> {
        let file = self.resolve(id)?;
        let mut input = self.open_saved(&file)?;
        let (session, custom_title, session_guard) = self.control_summary(&file, &mut input)?;
        ensure!(
            !file.archived && !session.archived,
            "已归档 Claude 会话不能恢复"
        );
        ensure!(!session.archive_incomplete, "Claude 会话归档不完整");
        ensure!(session.permission_known, "无法确认原 Claude 会话权限模式");
        ensure!(
            known_permission_mode(&session.permission_mode),
            "Claude 权限模式无效"
        );
        let profile_identity = self.profile_identity()?;
        let cwd = PathBuf::from(&session.cwd)
            .canonicalize()
            .context("Claude 原工作目录不可用")?;
        ensure!(cwd.is_dir(), "Claude 原工作目录不可用");
        let executable = find_cli_executable()?;
        let executable_identity = executable_identity(&executable)?;
        Ok((
            ClaudeResumeTarget {
                session,
                profile_dir: self.profile_dir.canonicalize()?,
                executable,
                executable_identity,
                cwd,
                profile_identity,
                session_guard,
            },
            custom_title,
            input,
        ))
    }

    fn verify_session_registry(&self, native_id: Uuid, child: Option<(u32, &str)>) -> Result<()> {
        self.verify_registry(Some(native_id), child)
    }

    fn verify_registry(&self, native_id: Option<Uuid>, child: Option<(u32, &str)>) -> Result<()> {
        let registry = self.profile_dir.join("sessions");
        let metadata = match fs::symlink_metadata(&registry) {
            Ok(metadata) => metadata,
            Err(error) if child.is_none() && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        ensure!(
            metadata.is_dir() && !bridge_platform::verified_path::is_reparse(&metadata),
            "无法确认 Claude 会话是否仍在其他终端运行"
        );
        let mut matched = false;
        for entry in fs::read_dir(registry)? {
            let entry = entry?;
            if entry.path().extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(
                metadata.is_file()
                    && !bridge_platform::verified_path::is_reparse(&metadata)
                    && metadata.len() <= 65_536,
                "无法确认 Claude 会话是否仍在其他终端运行"
            );
            let value: Value =
                serde_json::from_slice(&fs::read(&path)?).context("Claude CLI 会话注册记录无效")?;
            if let Some(id) = native_id
                && value.get("sessionId").and_then(Value::as_str) != Some(id.to_string().as_str())
            {
                continue;
            }
            let pid = value
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .context("Claude CLI 会话进程标识无效")?;
            ensure!(
                path.file_stem().and_then(|value| value.to_str()) == Some(pid.to_string().as_str()),
                "Claude CLI 会话进程标识不匹配"
            );
            let token = value
                .get("procStart")
                .and_then(Value::as_str)
                .context("无法核验 Claude CLI 会话进程代次")?;
            #[cfg(windows)]
            let domain = None;
            #[cfg(target_os = "linux")]
            let domain = value.get("pidDomain").and_then(Value::as_str);
            #[cfg(target_os = "macos")]
            let domain = Some("darwin");
            let running = bridge_platform::process_generation_matches(pid, token, domain)?;
            #[cfg(windows)]
            if native_id.is_none() {
                ensure!(
                    value.get("pidDomain").is_none()
                        && value.get("procStartFt").is_none()
                        && token
                            .parse::<u64>()
                            .is_ok_and(|start| start != 0 && start.to_string() == token),
                    "Claude Code 进程登记不明确"
                );
                ensure!(!running, "请先正常退出 Claude Code");
                continue;
            }
            ensure!(running, "Claude CLI 会话进程身份无法确认");
            let Some((expected_pid, cwd_identity)) = child else {
                anyhow::bail!("Claude 会话仍在其他 Claude Code 进程中运行，请先在原终端结束");
            };
            ensure!(pid == expected_pid && !matched, "Claude 会话存在其他写入者");
            let cwd = value["cwd"]
                .as_str()
                .context("Claude 会话登记缺少工作目录")?;
            ensure!(
                Path::new(cwd).is_absolute() && directory_identity(Path::new(cwd))? == cwd_identity,
                "Claude 会话登记的工作目录不匹配"
            );
            matched = true;
        }
        ensure!(
            child.is_none() || matched,
            "Claude 子进程尚未登记选定的会话"
        );
        Ok(())
    }

    fn read_page(
        &self,
        file: &SavedFile,
        input: &mut fs::File,
        before: Option<&str>,
        limit: usize,
        whole_turns: bool,
    ) -> Result<(Vec<HistoryEvent>, Option<String>, bool)> {
        let identity = gateway_id(&self.origin, file.native_id);
        let mut input = BufReader::new(input);
        let length =
            usize::try_from(input.get_ref().metadata()?.len()).context("Claude 历史文件过大")?;
        ensure!(
            stamp_metadata(&input.get_ref().metadata()?)? == file.stamp,
            HistoryChanged
        );
        let mut end = length;
        if let Some(cursor) = before {
            let raw = URL_SAFE_NO_PAD
                .decode(cursor)
                .context("Claude 历史游标无效")?;
            let cursor: Cursor = serde_json::from_slice(&raw).context("Claude 历史游标无效")?;
            ensure!(
                cursor.identity == identity && cursor.stamp == file.stamp && cursor.offset <= end,
                "Claude 历史已变化，请重新加载最近记录"
            );
            if cursor.offset > 0 {
                input.seek(SeekFrom::Start((cursor.offset - 1) as u64))?;
                let mut previous = [0u8; 1];
                input.read_exact(&mut previous)?;
                ensure!(previous[0] == b'\n', "Claude 历史游标无效");
            }
            end = cursor.offset;
        }
        if end > 0 {
            input.seek(SeekFrom::Start((end - 1) as u64))?;
            let mut last = [0u8; 1];
            input.read_exact(&mut last)?;
            if last[0] == b'\n' {
                end -= 1;
            }
        }
        let window_start = end.saturating_sub(MAX_PAGE_BYTES);
        input.seek(SeekFrom::Start(window_start as u64))?;
        let mut start = window_start;
        if window_start > 0 {
            start += skip_to_next_line(&mut input, MAX_PAGE_BYTES)?;
            input.seek(SeekFrom::Start(start as u64))?;
        }
        let mut bytes = vec![0u8; end.saturating_sub(start)];
        input.read_exact(&mut bytes)?;
        let mut pos = bytes.len();
        let mut visible = 0usize;
        let mut events = Vec::new();
        let mut boundary = end;
        let mut pending_duration = None;
        let native = file.native_id.to_string();
        while pos > 0 {
            while pos > 0 && bytes[pos - 1] == b'\n' {
                pos -= 1;
            }
            if pos == 0 {
                break;
            }
            let line_start = bytes[..pos]
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |index| index + 1);
            let line = &bytes[line_start..pos];
            pos = line_start;
            let line_offset = start + line_start;
            boundary = line_offset;
            // In reverse order, only the very next raw record can own a duration.
            // Even an unrecognized or malformed line breaks that association.
            let duration = pending_duration.take();
            let Ok(mut event) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            let Some(object) = event.as_object() else {
                continue;
            };
            let kind = object
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !matches!(kind, "user" | "assistant" | "result" | "system") {
                continue;
            }
            if kind == "system" && event["subtype"] == "turn_duration" {
                pending_duration = Some(event);
                continue;
            }
            let clock = duration
                .as_ref()
                .and_then(|record| timing::clock(&event, record, &native));
            let synthetic = object
                .get("isSynthetic")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || object
                    .get("isMeta")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            let sidechain = object
                .get("isSidechain")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let visible_text = matches!(kind, "user" | "assistant")
                && !synthetic
                && !sidechain
                && event_text(&event).is_some();
            let question = visible_text && kind == "user";
            if visible_text {
                visible += 1;
            }
            if (visible_text || (whole_turns && matches!(kind, "user" | "assistant")))
                && object.get("uuid").and_then(Value::as_str).is_none()
                && event
                    .pointer("/message/id")
                    .and_then(Value::as_str)
                    .is_none()
            {
                event["uuid"] = Value::String(format!("file:{line_offset}"));
            }
            events.push(HistoryEvent { data: event, clock });
            if visible >= limit && (!whole_turns || question) {
                break;
            }
        }
        let has_more = boundary > 0 && (visible >= limit || start > 0);
        events.reverse();
        let cursor = has_more.then(|| {
            URL_SAFE_NO_PAD.encode(
                serde_json::to_vec(&Cursor {
                    identity,
                    stamp: file.stamp.clone(),
                    offset: boundary,
                })
                .expect("cursor serialization cannot fail"),
            )
        });
        self.confirm_unchanged(file, input.get_ref())?;
        Ok((events, cursor, has_more))
    }

    fn open_saved(&self, file: &SavedFile) -> Result<fs::File> {
        if file.archived {
            self.open_archived(file)
        } else {
            bridge_platform::open_readonly_file_nofollow(&file.path)
                .with_context(|| format!("无法读取 Claude 历史：{}", file.path.display()))
        }
    }

    fn confirm_unchanged(&self, file: &SavedFile, input: &fs::File) -> Result<()> {
        ensure!(
            stamp_metadata(&input.metadata()?)? == file.stamp,
            HistoryChanged
        );
        if file.archived {
            let _ = self.open_archived(file)?;
        } else {
            ensure!(stamp(&file.path)? == file.stamp, HistoryChanged);
        }
        Ok(())
    }

    fn open_archived(&self, file: &SavedFile) -> Result<fs::File> {
        #[cfg(test)]
        if let Some(domain) = self.archive_domain.as_deref() {
            return archive::open_verified_with_domain(
                &self.profile_dir,
                file.native_id,
                &file.stamp,
                domain,
            );
        }
        archive::open_verified(&self.profile_dir, file.native_id, &file.stamp)
    }

    fn incomplete_session(&self, native_id: Uuid) -> ClaudeSession {
        ClaudeSession {
            id: gateway_id(&self.origin, native_id),
            native_id,
            provider: "claude".into(),
            backend: "cli".into(),
            mode: "cli".into(),
            host: "local".into(),
            title: "Claude Code 归档待核对".into(),
            cwd: String::new(),
            model: String::new(),
            context_usage: None,
            permission_mode: String::new(),
            permission_known: false,
            updated_at: 0.0,
            archived: true,
            archive_incomplete: true,
            origin: self.origin.clone(),
            capabilities: ClaudeCapabilities::default(),
            access: ClaudeAccess::saved_cli(),
        }
    }
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    line: &mut Vec<u8>,
    limit: usize,
) -> Result<Option<usize>> {
    line.clear();
    let mut length = 0usize;
    let mut oversized = false;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok((length > 0).then_some(if oversized { limit + 1 } else { length }));
        }
        let newline = buffer.iter().position(|byte| *byte == b'\n');
        let consumed = newline.map_or(buffer.len(), |index| index + 1);
        if !oversized && length.saturating_add(consumed) <= limit {
            line.extend_from_slice(&buffer[..consumed]);
        } else {
            oversized = true;
            line.clear();
        }
        reader.consume(consumed);
        length = length.saturating_add(consumed).min(limit + 1);
        if newline.is_some() {
            return Ok(Some(if oversized { limit + 1 } else { length }));
        }
    }
}

fn skip_to_next_line<R: BufRead>(reader: &mut R, limit: usize) -> Result<usize> {
    let mut consumed = 0usize;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            anyhow::bail!("Claude 历史单行超过扫描限制");
        }
        let newline = buffer.iter().position(|byte| *byte == b'\n');
        let count = newline.map_or(buffer.len(), |index| index + 1);
        ensure!(
            consumed.saturating_add(count) <= limit,
            "Claude 历史单行超过扫描限制"
        );
        reader.consume(count);
        consumed += count;
        if newline.is_some() {
            return Ok(consumed);
        }
    }
}

fn stamp(path: &Path) -> Result<FileStamp> {
    stamp_metadata(&fs::metadata(path)?)
}

fn known_permission_mode(value: &str) -> bool {
    matches!(
        value,
        "default" | "acceptEdits" | "plan" | "dontAsk" | "auto" | "bypassPermissions"
    )
}

fn profile_file_identity(path: &Path) -> Result<Option<String>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= 8 * 1024 * 1024,
        "Claude 配置文件无效"
    );
    let bytes = fs::read(path)?;
    if path.file_name().and_then(|value| value.to_str()) == Some(".credentials.json") {
        ensure!(!bytes.is_empty(), "Claude 认证记录为空");
    }
    Ok(Some(format!("{:x}", Sha256::digest(bytes))))
}

fn settings_has_auth_environment(path: &Path) -> Result<bool> {
    let settings = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).context("Claude 设置文件无效")?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let Some(environment) = settings.get("env").and_then(Value::as_object) else {
        return Ok(false);
    };
    Ok([
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ]
    .iter()
    .any(|key| {
        environment
            .get(*key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    }))
}

pub(crate) fn executable_identity(path: &Path) -> Result<String> {
    let canonical = path.canonicalize()?;
    let metadata = fs::metadata(&canonical)?;
    ensure!(
        metadata.is_file(),
        "Claude CLI executable is not a regular file"
    );
    let stamp = stamp_metadata(&metadata)?;
    let identity = serde_json::to_vec(&(canonical, stamp))?;
    Ok(format!("{:x}", Sha256::digest(identity)))
}

pub(crate) fn directory_identity(path: &Path) -> Result<String> {
    #[cfg(windows)]
    {
        let identity = bridge_platform::inspect_local_directory(path)
            .context("Claude project directory identity is unavailable")?;
        Ok(identity.object_id)
    }
    #[cfg(not(windows))]
    {
        let canonical = path.canonicalize()?;
        let metadata = fs::metadata(&canonical)?;
        ensure!(metadata.is_dir(), "Claude project directory is invalid");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(format!("unix:{}:{}", metadata.dev(), metadata.ino()))
        }
        #[cfg(not(unix))]
        {
            let identity = serde_json::to_vec(&(canonical, stamp_metadata(&metadata)?))?;
            Ok(format!("path:{:x}", Sha256::digest(identity)))
        }
    }
}

fn find_cli_executable() -> Result<PathBuf> {
    #[cfg(windows)]
    let mut unsupported_launcher = false;
    if let Some(path) = env::var_os("PATH") {
        for directory in env::split_paths(&path) {
            #[cfg(windows)]
            {
                if let Some(executable) = executable_candidate(&directory.join("claude.exe"))? {
                    return Ok(executable);
                }
                let launcher_exists = ["claude.cmd", "claude.bat", "claude.ps1"]
                    .iter()
                    .any(|name| directory.join(name).is_file());
                if launcher_exists {
                    if let Some(executable) = windows_npm_cli_executable(&directory)? {
                        return Ok(executable);
                    }
                    unsupported_launcher = true;
                }
            }
            #[cfg(not(windows))]
            if let Some(executable) = executable_candidate(&directory.join("claude"))? {
                return Ok(executable);
            }
        }
    }

    #[cfg(target_os = "macos")]
    let fallback_paths = [
        PathBuf::from("/opt/homebrew/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
    ];
    #[cfg(target_os = "linux")]
    let fallback_paths = [
        PathBuf::from("/usr/local/bin/claude"),
        PathBuf::from("/usr/bin/claude"),
    ];
    #[cfg(windows)]
    let fallback_paths: [PathBuf; 0] = [];
    for candidate in fallback_paths {
        if let Some(executable) = executable_candidate(&candidate)? {
            return Ok(executable);
        }
    }
    #[cfg(windows)]
    if unsupported_launcher {
        anyhow::bail!(
            "Claude npm shim was found, but its native executable could not be resolved safely"
        );
    }
    anyhow::bail!("Claude Code CLI executable is unavailable")
}

#[cfg(windows)]
fn windows_npm_cli_executable(directory: &Path) -> Result<Option<PathBuf>> {
    if !["claude.cmd", "claude.bat", "claude.ps1"]
        .iter()
        .any(|name| directory.join(name).is_file())
    {
        return Ok(None);
    }
    let native = directory
        .join("node_modules")
        .join("@anthropic-ai")
        .join("claude-code")
        .join("bin")
        .join("claude.exe");
    executable_candidate(&native)
}

fn executable_candidate(path: &Path) -> Result<Option<PathBuf>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    let canonical = path.canonicalize()?;
    let metadata = fs::metadata(&canonical)?;
    if !metadata.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            metadata.permissions().mode() & 0o111 != 0,
            "Claude CLI is not executable"
        );
    }
    Ok(Some(canonical))
}

fn valid_guard(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn stamp_metadata(metadata: &fs::Metadata) -> Result<FileStamp> {
    let modified_ns = metadata
        .modified()
        .unwrap_or(UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    #[cfg(unix)]
    let (device, inode) = {
        use std::os::unix::fs::MetadataExt;
        (Some(metadata.dev()), Some(metadata.ino()))
    };
    #[cfg(not(unix))]
    let (device, inode) = (None, None);
    Ok(FileStamp {
        len: metadata.len(),
        modified_ns,
        device,
        inode,
    })
}

fn gateway_id(origin: &str, native_id: Uuid) -> String {
    format!("claude:{origin}:{native_id}")
}

fn native_id(origin: &str, id: &str) -> Option<Uuid> {
    let prefix = format!("claude:{origin}:");
    id.strip_prefix(&prefix)
        .and_then(|value| Uuid::parse_str(value).ok())
}

fn event_text(event: &Value) -> Option<String> {
    sync::block_text(event.pointer("/message/content")?)
}

fn transcript(events: &[HistoryEvent]) -> Vec<ClaudeMessage> {
    let mut result = Vec::new();
    for (index, HistoryEvent { data: event, clock }) in events.iter().enumerate() {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(kind, "user" | "assistant")
            || event
                .get("isSynthetic")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || event
                .get("isMeta")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || event
                .get("isSidechain")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        let Some(text) = event_text(event) else {
            continue;
        };
        let event_id = event
            .get("uuid")
            .and_then(Value::as_str)
            .or_else(|| event.pointer("/message/id").and_then(Value::as_str))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("event:{index}"));
        let role = if kind == "user" { "user" } else { "assistant" };
        result.push(ClaudeMessage {
            id: format!("{event_id}:text:0"),
            event_id,
            role: role.into(),
            text,
            turn_started_at: clock.map(|value| value.start),
            turn_completed_at: clock.map(|value| value.end),
            turn_status: clock.map(|_| "completed".into()),
            phase: clock.map(|_| "final_answer".into()),
            turn_completion_known: clock.map(|_| true),
            timestamp: event
                .get("timestamp")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    result
}

fn turns(events: &[HistoryEvent]) -> Vec<ClaudeTurn> {
    events
        .iter()
        .map(|row| &row.data)
        .filter(|event| event["type"] == "result" && timing::primary(event))
        .filter_map(|event| {
            let id = event.get("uuid").and_then(Value::as_str)?;
            let subtype = event
                .get("subtype")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let failed = event.get("is_error").and_then(Value::as_bool) == Some(true)
                || subtype.starts_with("error_");
            let completed = subtype == "success"
                && event.get("is_error").and_then(Value::as_bool) == Some(false)
                && event.get("num_turns").and_then(Value::as_i64) != Some(0);
            (failed || completed).then(|| ClaudeTurn {
                turn_id: id.into(),
                status: if failed { "failed" } else { "completed" }.into(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    use tempfile::tempdir;

    fn fixture() -> (tempfile::TempDir, ClaudeCliStore, Uuid) {
        let root = tempdir().unwrap();
        fs::write(root.path().join(".credentials.json"), "fixture-auth").unwrap();
        let project = root.path().join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let id = Uuid::new_v4();
        let path = project.join(format!("{id}.jsonl"));
        let mut file = fs::File::create(path).unwrap();
        writeln!(file, "{}", serde_json::json!({"type":"mode","mode":"plan"})).unwrap();
        for number in 0..4 {
            writeln!(file, "{}", serde_json::json!({"type":"user","uuid":format!("u-{number}"),"cwd":"C:/repo","message":{"role":"user","content":format!("question-{number}")}})).unwrap();
            writeln!(file, "{}", serde_json::json!({"type":"assistant","uuid":format!("a-{number}"),"cwd":"C:/repo","message":{"role":"assistant","model":"claude-test","content":format!("answer-{number}")}})).unwrap();
        }
        let profile = root.path().to_owned();
        (
            root,
            ClaudeCliStore::new(profile, "fixture")
                .with_archive_domain("linux:0123456789abcdef0123456789abcdef"),
            id,
        )
    }

    #[test]
    fn list_and_detail_are_passive_and_provider_specific() {
        let (_root, store, id) = fixture();
        assert_eq!(store.files().unwrap().files.len(), 1);
        let list = store.list().unwrap();
        assert_eq!(list.sessions.len(), 1);
        let session = &list.sessions[0];
        assert_eq!(session.provider, "claude");
        assert_eq!(session.backend, "cli");
        assert!(session.access.read_only);
        assert!(session.permission_known);
        assert!(!session.capabilities.send);
        let detail = store.detail(&session.id, None, 2).unwrap();
        assert_eq!(detail.session.native_id, id);
        assert_eq!(detail.messages.len(), 2);
        assert!(detail.history.has_more);
        assert!(detail.profile_identity.is_some());
    }

    #[test]
    fn permission_mode_is_not_inferred_when_history_omits_it() {
        let (_root, store, _id) = fixture();
        let session = store.list().unwrap().sessions.remove(0);
        let file = store.resolve(&session.id).unwrap();
        let contents = fs::read_to_string(&file.path).unwrap();
        let contents = contents
            .lines()
            .filter(|line| !line.contains("\"type\":\"mode\""))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&file.path, contents).unwrap();

        let detail = store.detail(&session.id, None, 10).unwrap();
        assert_eq!(detail.session.permission_mode, "default");
        assert!(!detail.session.permission_known);
    }

    #[test]
    fn exit_marker_preserves_only_explicit_permission_evidence() {
        let (_root, store, id) = fixture();
        let path = store
            .profile_dir()
            .join("projects/demo")
            .join(format!("{id}.jsonl"));
        let mut log = fs::File::create(path).unwrap();
        let mut append = |event: Value| {
            writeln!(log, "{event}").unwrap();
            let session = store.list().unwrap().sessions.remove(0);
            session.permission_known.then_some(session.permission_mode)
        };
        let normal = serde_json::json!({"type":"mode","mode":"normal"});
        let user = |mode| serde_json::json!({"type":"user","cwd":"/repo","permissionMode":mode});
        assert_eq!(
            append(serde_json::json!({"type":"user","cwd":"/repo"})),
            None
        );
        assert_eq!(append(normal.clone()), None);
        assert_eq!(append(user("default")).as_deref(), Some("default"));
        assert_eq!(append(user("plan")).as_deref(), Some("plan"));
        assert_eq!(append(serde_json::json!({"type":"user","isSidechain":true,"permissionMode":"bypassPermissions"})).as_deref(), Some("plan"));
        assert_eq!(append(normal.clone()).as_deref(), Some("plan"));
        assert_eq!(
            append(serde_json::json!({"type":"mode","mode":"unknown"})),
            None
        );
        assert_eq!(append(normal), None);
    }

    #[test]
    fn creation_requires_unique_local_history_and_the_main_project() -> Result<()> {
        let (root, remote, id) = fixture();
        let store = ClaudeCliStore::new(root.path(), "local");
        let project = root.path().join("work");
        fs::create_dir(&project)?;
        let cwd = project.canonicalize()?;
        let file = root
            .path()
            .join("projects/demo")
            .join(format!("{id}.jsonl"));
        let primary =
            serde_json::json!({"type":"user","sessionId":id,"permissionMode":"plan","cwd":cwd});
        let side = serde_json::json!({"type":"assistant","isSidechain":true,"cwd":root.path(),"message":{"model":"side-model"}});
        fs::write(&file, format!("{primary}\n{side}\n"))?;
        ensure!(remote.known_creation_projects().is_err());
        let first = store.known_creation_projects()?;
        assert_eq!(first, vec![(cwd.clone(), directory_identity(&cwd)?)]);
        assert_ne!(store.list()?.sessions[0].model, "side-model");
        fs::rename(&project, root.path().join("previous"))?;
        fs::create_dir(&project)?;
        assert_ne!(store.known_creation_projects()?, first);
        let duplicate = root.path().join("projects/duplicate");
        fs::create_dir(&duplicate)?;
        fs::copy(&file, duplicate.join(file.file_name().unwrap()))?;
        assert!(store.known_creation_projects()?.is_empty());
        Ok(())
    }

    #[test]
    fn profile_identity_changes_with_auth_files_without_changing_session_id() {
        let (root, store, _id) = fixture();
        fs::write(root.path().join("settings.json"), "{\"model\":\"sonnet\"}").unwrap();
        fs::write(root.path().join(".credentials.json"), "credential-one").unwrap();
        let first = store.list().unwrap().sessions.remove(0);
        let first_detail = store.detail(&first.id, None, 10).unwrap();
        let first_identity = first_detail.profile_identity.clone();
        let public = serde_json::to_string(&first_detail).unwrap();
        assert!(!public.contains("credential-one"));
        assert!(!public.contains(root.path().to_string_lossy().as_ref()));

        fs::write(root.path().join(".credentials.json"), "credential-two").unwrap();
        let second = store.list().unwrap().sessions.remove(0);
        let second_identity = store.detail(&second.id, None, 10).unwrap().profile_identity;

        assert_eq!(first.id, second.id);
        assert_ne!(first_identity, second_identity);
    }

    #[test]
    fn create_confirmation_requires_the_exact_persisted_user_uuid_and_profile() -> Result<()> {
        let root = tempdir()?;
        let profile = root.path().join("profile");
        let cwd = root.path().join("project");
        fs::create_dir_all(&profile)?;
        fs::create_dir_all(&cwd)?;
        fs::write(profile.join(".credentials.json"), "fixture-auth")?;
        let native_id = Uuid::new_v4();
        let message_uuid = Uuid::new_v4();
        let project = profile.join("projects/demo");
        fs::create_dir_all(&project)?;
        let path = project.join(format!("{native_id}.jsonl"));
        let mut file = fs::File::create(path)?;
        writeln!(file, "{}", serde_json::json!({"type":"mode","mode":"plan"}))?;
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"user","uuid":message_uuid,"cwd":cwd,"message":{"role":"user","content":"first prompt"}
            })
        )?;
        let store = ClaudeCliStore::new(&profile, "local");
        let executable = std::env::current_exe()?;
        let cwd_identity = directory_identity(&cwd)?;
        let target = ClaudeCreateTarget {
            native_id,
            origin: "local".into(),
            profile_dir: profile.canonicalize()?,
            executable_identity: executable_identity(&executable)?,
            executable,
            cwd: cwd.canonicalize()?,
            cwd_identity,
            profile_identity: store.profile_identity()?,
        };

        let detail = store
            .confirm_created_message(&target, message_uuid)?
            .context("persisted user message was not confirmed")?;
        assert_eq!(detail.session.native_id, native_id);
        assert_eq!(
            directory_identity(Path::new(&detail.session.cwd))?,
            target.cwd_identity
        );
        assert_eq!(detail.messages[0].event_id, message_uuid.to_string());
        assert!(
            store
                .confirm_created_message(&target, Uuid::new_v4())?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn directory_identity_changes_when_the_selected_path_is_replaced() -> Result<()> {
        let root = tempdir()?;
        let cwd = root.path().join("project");
        fs::create_dir(&cwd)?;
        let initial = directory_identity(&cwd)?;
        fs::rename(&cwd, root.path().join("original-project"))?;
        fs::create_dir(&cwd)?;
        assert_ne!(initial, directory_identity(&cwd)?);
        Ok(())
    }

    #[test]
    fn profile_identity_fails_closed_without_an_authentication_source() {
        let (root, store, _id) = fixture();
        fs::remove_file(root.path().join(".credentials.json")).unwrap();
        assert!(store.profile_identity().is_err());
    }

    #[test]
    fn guard_format_accepts_only_sha256_hex() {
        assert!(valid_guard(&"a".repeat(64)));
        assert!(valid_guard(&"F".repeat(64)));
        assert!(!valid_guard(&"g".repeat(64)));
        assert!(!valid_guard(&"a".repeat(63)));
        assert!(!valid_guard(&format!("{}0", "a".repeat(64))));
    }

    #[cfg(windows)]
    #[test]
    fn windows_npm_shim_resolves_to_native_executable_without_running_shell() -> Result<()> {
        let root = tempdir()?;
        fs::write(root.path().join("claude.cmd"), "@echo off\r\n")?;
        let native = root
            .path()
            .join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");
        fs::create_dir_all(native.parent().unwrap())?;
        fs::write(&native, b"fixture executable")?;

        assert_eq!(
            windows_npm_cli_executable(root.path())?,
            Some(native.canonicalize()?)
        );
        Ok(())
    }

    #[test]
    fn session_guard_changes_when_the_saved_history_changes() {
        let (_root, store, _id) = fixture();
        let session = store.list().unwrap().sessions.remove(0);
        let first = store.detail(&session.id, None, 10).unwrap().session_guard;
        let file = store.resolve(&session.id).unwrap();
        let mut output = fs::OpenOptions::new().append(true).open(file.path).unwrap();
        writeln!(
            output,
            "{}",
            serde_json::json!({"type":"result","uuid":"new-turn"})
        )
        .unwrap();

        let second = store.detail(&session.id, None, 10).unwrap().session_guard;
        assert_ne!(first, second);
    }

    #[test]
    fn latest_window_and_control_recheck_appends_but_never_follow_a_replacement() -> Result<()> {
        let (_root, store, native) = fixture();
        let id = gateway_id(&store.origin, native);
        let file = store.resolve(&id)?;
        let opened = store.open_saved(&file)?;
        let mut control = store.open_saved(&file)?;
        let old = store.saved_history(&id, None, 2)?;
        let append = |path: &Path| -> Result<()> {
            let mut output = fs::OpenOptions::new().append(true).open(path)?;
            writeln!(output, r#"{{"type":"mode","mode":"normal"}}"#)?;
            Ok(())
        };
        append(&file.path)?;
        let latest = store.read_window(&file, opened, None, 2, false)?;
        assert_eq!(latest.session.permission_mode, "plan");
        assert_ne!(latest.session_guard, old.session_guard);
        let (session, _, guard) = store.control_summary(&file, &mut control)?;
        assert_eq!(session.permission_mode, "plan");
        assert_eq!(guard, latest.session_guard);
        assert_eq!(
            latest.session_guard,
            store.sync_history(&id, None, 2)?.session_guard
        );
        assert_eq!(transcript(&latest.events), old.messages);
        assert!(
            store
                .sync_history(&id, old.history.before.as_deref(), 2)
                .is_err()
        );

        let file = store.resolve(&id)?;
        let opened = store.open_saved(&file)?;
        let mut control = store.open_saved(&file)?;
        let moved = file.path.with_extension("backup");
        fs::rename(&file.path, &moved)?;
        fs::copy(&moved, &file.path)?;
        append(&file.path)?;
        assert!(matches!(store.control_summary(&file, &mut control),
            Err(error) if error.is::<HistoryChanged>()));
        assert!(matches!(store.read_window(&file, opened, None, 2, true),
            Err(error) if error.is::<HistoryChanged>()));
        Ok(())
    }

    #[test]
    fn saved_timing_is_bound_to_the_adjacent_primary_answer_before_paging() -> Result<()> {
        let (root, store, native) = fixture();
        let id = gateway_id(&store.origin, native);
        let path = root.path().join(format!("projects/demo/{native}.jsonl"));
        let prompt = serde_json::json!({"type":"user", "uuid":"q", "sessionId":native,"cwd":"C:/repo",
            "message":{"role":"user", "content":"question"}});
        let answer = serde_json::json!({"type":"assistant", "uuid":"a", "sessionId":native,
            "message":{"role":"assistant", "content":"reply"}});
        let duration = serde_json::json!({"type":"system", "subtype":"turn_duration", "sessionId":native,
            "parentUuid":"a", "durationMs":125000, "timestamp":"2026-01-01T08:02:05.123456789+08:00"});
        fs::write(&path, format!("{prompt}\n{answer}\n{duration}\n"))?;
        let detail = store.saved_history(&id, None, 1)?;
        let reply = &detail.messages[0];
        assert_eq!(reply.turn_completed_at, Some(1_767_225_725_123));
        assert_eq!(reply.turn_started_at, Some(1_767_225_600_123));
        assert_eq!(reply.turn_status.as_deref(), Some("completed"));
        let earlier = store.saved_history(&id, detail.history.before.as_deref(), 1)?;
        assert_eq!(earlier.messages[0].text, "question");
        assert!(earlier.messages[0].turn_started_at.is_none());
        let latest = store.sync_history(&id, None, 1)?;
        assert_eq!(latest.rows[1].turn_completed_at, reply.turn_completed_at);
        assert!(latest.rows[1].completed);
        for middle in [
            prompt.to_string(),
            "{broken".to_owned(),
            r#"{"type":"progress"}"#.to_owned(),
        ] {
            fs::write(&path, format!("{prompt}\n{answer}\n{middle}\n{duration}\n"))?;
            let detail = store.saved_history(&id, None, 4)?;
            assert!(
                detail
                    .messages
                    .iter()
                    .all(|item| item.turn_completed_at.is_none())
            );
        }
        Ok(())
    }

    #[test]
    fn cursor_pages_oldest_records_and_rejects_mutation() {
        let (_root, store, _id) = fixture();
        let session = &store.list().unwrap().sessions[0];
        let first = store.detail(&session.id, None, 2).unwrap();
        let cursor = first.history.before.clone().unwrap();
        let second = store.detail(&session.id, Some(&cursor), 2).unwrap();
        assert_eq!(second.messages[0].text, "question-2");
        let path = store
            .profile_dir()
            .join("projects/demo")
            .join(format!("{}.jsonl", session.native_id));
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(file, "{}", serde_json::json!({"type":"result","uuid":"r"})).unwrap();
        assert!(store.detail(&session.id, Some(&cursor), 2).is_err());
    }

    #[test]
    fn transcript_omits_sidechains_and_non_text_events_without_spending_page_limit() {
        let (_root, store, _id) = fixture();
        let session = &store.list().unwrap().sessions[0];
        let path = store
            .profile_dir()
            .join("projects/demo")
            .join(format!("{}.jsonl", session.native_id));
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"user","uuid":"branch","isSidechain":true,
                "message":{"role":"user","content":"private branch"}
            })
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"assistant","uuid":"tool-only",
                "message":{"role":"assistant","content":[{"type":"tool_use","name":"Read"}]}
            })
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"assistant","uuid":"tail",
                "message":{"role":"assistant","content":"visible tail"}
            })
        )
        .unwrap();

        let detail = store.detail(&session.id, None, 1).unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].text, "visible tail");
        assert!(detail.history.has_more);
        let older = store
            .detail(&session.id, detail.history.before.as_deref(), 1)
            .unwrap();
        assert_eq!(older.messages.len(), 1);
        assert_eq!(older.messages[0].text, "answer-3");
    }

    #[test]
    fn history_page_reads_only_a_bounded_tail_of_large_logs() {
        let (_root, store, _id) = fixture();
        let session = &store.list().unwrap().sessions[0];
        let path = store
            .profile_dir()
            .join("projects/demo")
            .join(format!("{}.jsonl", session.native_id));
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        let noise = serde_json::json!({"type":"progress","data":"x".repeat(1200)}).to_string();
        for _ in 0..5000 {
            writeln!(file, "{noise}").unwrap();
        }
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"assistant","uuid":"tail",
                "message":{"role":"assistant","content":"bounded tail"}
            })
        )
        .unwrap();

        let detail = store.detail(&session.id, None, 1).unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].text, "bounded tail");
        assert!(detail.history.has_more);
    }

    #[test]
    fn symlinked_project_files_are_ignored() {
        let root = tempdir().unwrap();
        let project = root.path().join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let id = Uuid::new_v4();
        let outside = root.path().join("outside.jsonl");
        fs::write(&outside, "{}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, project.join(format!("{id}.jsonl"))).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&outside, project.join(format!("{id}.jsonl"))).unwrap();
        assert!(
            ClaudeCliStore::new(root.path(), "fixture")
                .list()
                .unwrap()
                .sessions
                .is_empty()
        );
    }
}
