use crate::approvals::{Approvals, ClaudeApproval, ClaudeApprovalResponse};
use crate::skills::{self, Skill};
use crate::suggestion::{ClaudeSuggestion, SuggestionState};
use crate::{
    ClaudeCliStore, ClaudeCreateTarget, ClaudeModelCatalog, ClaudeResumeTarget,
    sanitize_model_catalog,
};
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    ffi::OsString,
    future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{broadcast, mpsc, oneshot, watch},
    task::{AbortHandle, JoinHandle},
    time::{Instant, sleep, sleep_until, timeout, timeout_at},
};
use uuid::Uuid;

mod compact;
mod models;
mod release;
mod rename;
pub use models::{ClaudeAppliedSettings, ClaudeSessionModels};
pub use release::{ClaudeConnections, ClaudeReleaseRequest};

const MAX_JSON_LINE_BYTES: usize = 1024 * 1024;
const EVENT_CAPACITY: usize = 32;
const COMMAND_CAPACITY: usize = 8;
const MAX_TRACKED_OPERATIONS: usize = 4096;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const INPUT_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(10);
const CONTROL_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const ABORT_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeRuntimeStatus {
    Starting,
    Idle,
    Running,
    ApprovalRequired,
    Interrupting,
    Interrupted,
    Closing,
    Exited,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeRuntimeEvent {
    pub session_id: Uuid,
    pub owner_generation: Uuid,
    pub status: ClaudeRuntimeStatus,
}

pub struct ClaudeCliRuntime {
    session_id: Uuid,
    release_key: watch::Receiver<Uuid>,
    skill_revision: watch::Receiver<Option<Uuid>>,
    permission_mode: String,
    owner_generation: Uuid,
    profile_identity: String,
    session_guard: String,
    commands: mpsc::Sender<RuntimeCommand>,
    events: broadcast::Sender<ClaudeRuntimeEvent>,
    state: Arc<Mutex<ClaudeRuntimeStatus>>,
    task: Option<JoinHandle<()>>,
    closed: bool,
    settings_unconfirmed: AtomicBool,
    creation_catalog: Option<([u8; 32], ClaudeModelCatalog)>,
    rename_supported: bool,
    compact_supported: bool,
    last_compaction: watch::Receiver<Option<crate::control::Compaction>>,
    approval_notices: watch::Receiver<Vec<Uuid>>,
}

pub struct ClaudeLaunchModel {
    pub model: String,
    pub effort: Option<String>,
    pub manual_model: bool,
    pub manual_effort: bool,
    pub scope: [u8; 32],
}

struct ClaudeLaunch {
    session_id: Uuid,
    profile_identity: String,
    session_guard: String,
    executable: PathBuf,
    executable_identity: String,
    cwd: PathBuf,
    profile_dir: PathBuf,
    arguments: Vec<OsString>,
    expected_permission: Option<String>,
    selection: Option<ClaudeLaunchModel>,
    fake_mode: Option<String>,
}

struct SessionIdentity {
    session: Uuid,
    cwd_identity: String,
    permission: String,
    owner: Registration,
}

#[derive(Clone)]
struct Registration {
    registered_pid: u32,
    store: ClaudeCliStore,
    profile_identity: String,
    executable: PathBuf,
    executable_identity: String,
}

impl SessionIdentity {
    fn matches_event(&self, message: &Value) -> bool {
        // A model switch can silently move an auto session to default. This
        // owner was authorized for the original permission mode only.
        if message["type"] == "system"
            && message["subtype"] == "status"
            && (message.get("permission_mode").is_some()
                || message
                    .get("permissionMode")
                    .is_some_and(|mode| mode != &self.permission))
        {
            return false;
        }
        if message["type"] == "system" && message["subtype"] == "init" {
            return verify_handshake_identity(
                message,
                self.session,
                &self.cwd_identity,
                Some(&self.permission),
            )
            .is_ok();
        }
        message.get("sessionId").is_none()
            && message.get("session_id").is_none_or(|value| {
                value.as_str().and_then(|id| Uuid::parse_str(id).ok()) == Some(self.session)
            })
    }

    async fn verify_owner(&self, child: &mut Child) -> Result<()> {
        let owner = self.owner.clone();
        let session = self.session;
        let cwd = self.cwd_identity.clone();
        tokio::task::spawn_blocking(move || {
            ensure!(
                owner.store.profile_identity()? == owner.profile_identity,
                "Claude profile changed during the session"
            );
            ensure!(
                crate::executable_identity(&owner.executable)? == owner.executable_identity,
                "Claude CLI executable changed during the session"
            );
            owner
                .store
                .verify_session_registry(session, Some((owner.registered_pid, cwd.as_str())))
        })
        .await??;
        ensure!(child.try_wait()?.is_none(), "Claude CLI process exited");
        Ok(())
    }
}

enum ControlRequest {
    Rename { session_id: Uuid, title: String },
    List,
    Read,
    Set(String),
    Effort(Option<String>),
}

impl ControlRequest {
    fn changes_settings(&self) -> bool {
        matches!(self, Self::Set(_) | Self::Effort(_))
    }

    fn frame(self) -> Value {
        match self {
            Self::Rename { session_id, title } => json!({
                "subtype":"rename_session", "source":"host", "session_id":session_id, "title":title
            }),
            Self::List => json!({"subtype":"list_models"}),
            Self::Read => json!({"subtype":"get_settings"}),
            Self::Set(value) => json!({"subtype":"set_model","model":value}),
            Self::Effort(level) => {
                json!({"subtype":"apply_flag_settings","settings":{"effortLevel":level}})
            }
        }
    }
}

enum Prompt {
    Text {
        text: String,
        message_uuid: Option<Uuid>,
        skill: Option<String>,
        images: Vec<ClaudeImage>,
    },
    Compact,
}

/// Constructed from bytes already verified by the upload store. A browser
/// cannot supply native content blocks or override a media source.
pub struct ClaudeImage {
    mime: String,
    data: String,
}

impl ClaudeImage {
    pub fn from_upload(mime: &str, bytes: &[u8]) -> Result<Self> {
        ensure!(matches!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ));
        ensure!(!bytes.is_empty() && bytes.len() <= 20 * 1024 * 1024);
        Ok(Self {
            mime: mime.into(),
            data: STANDARD.encode(bytes),
        })
    }

    fn into_block(self) -> Value {
        let mut block = json!({"type":"image","source":{"type":"base64","media_type":self.mime}});
        block["source"]["data"] = Value::String(self.data);
        block
    }
}

enum RuntimeCommand {
    Skills {
        response: oneshot::Sender<Option<Vec<Skill>>>,
    },
    Suggestion {
        operation: Uuid,
        response: oneshot::Sender<Option<ClaudeSuggestion>>,
    },
    Approvals {
        response: oneshot::Sender<Vec<ClaudeApproval>>,
    },
    Respond {
        operation_uuid: Uuid,
        decision: ClaudeApprovalResponse,
        response: oneshot::Sender<bool>,
    },
    Send {
        owner_generation: Uuid,
        operation_uuid: Uuid,
        prompt: Prompt,
        response: oneshot::Sender<std::result::Result<bool, &'static str>>,
    },
    Interrupt {
        owner_generation: Uuid,
        operation_uuid: Uuid,
        release: Option<release::Guard>,
        response: oneshot::Sender<std::result::Result<(), &'static str>>,
    },
    Release {
        guard: release::Guard,
        dispatch: tokio::sync::OwnedMutexGuard<()>,
        interrupted: bool,
        response: oneshot::Sender<bridge_domain::cli_release::Status>,
    },
    Control {
        request: ControlRequest,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        cancelled: Arc<AtomicBool>,
        response: oneshot::Sender<std::result::Result<Value, &'static str>>,
    },
    Close {
        response: oneshot::Sender<()>,
    },
    #[cfg(test)]
    StallForTest {
        started: oneshot::Sender<()>,
    },
}

struct PendingInterrupt {
    request_id: Uuid,
    release: bool,
    response: oneshot::Sender<std::result::Result<(), &'static str>>,
    deadline: Instant,
}

struct PendingControl {
    request_id: Uuid,
    empty_ack: bool,
    cancelled: Arc<AtomicBool>,
    response: oneshot::Sender<std::result::Result<Value, &'static str>>,
    deadline: Instant,
}

struct CancelControlOnDrop(Arc<AtomicBool>);

impl Drop for CancelControlOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct AbortRuntimeOnDrop(AbortHandle);

impl Drop for AbortRuntimeOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl ClaudeCliRuntime {
    pub async fn launch(target: ClaudeResumeTarget) -> Result<Self> {
        Self::launch_with_files(target, None).await
    }

    pub async fn launch_with_files(
        target: ClaudeResumeTarget,
        files: Option<&Path>,
    ) -> Result<Self> {
        let session_id = target.session.native_id;
        let (executable, cwd, profile_dir) = validate_target(&target)?;
        let arguments = cli_arguments(&target);
        let fake_mode = test_helper_mode(&executable, &target);
        let expected_permission = target.session.permission_mode.clone();
        Self::launch_stream(
            ClaudeLaunch {
                session_id,
                profile_identity: target.profile_identity,
                session_guard: target.session_guard,
                executable,
                executable_identity: target.executable_identity,
                cwd,
                profile_dir,
                arguments,
                expected_permission: Some(expected_permission),
                selection: None,
                fake_mode,
            },
            files,
        )
        .await
    }

    pub async fn launch_new(target: ClaudeCreateTarget) -> Result<Self> {
        Self::launch_with_model(target, None).await
    }

    pub async fn launch_with_model(
        target: ClaudeCreateTarget,
        selection: Option<ClaudeLaunchModel>,
    ) -> Result<Self> {
        Self::create_with_files(target, selection, None).await
    }

    pub(crate) async fn create_with_files(
        target: ClaudeCreateTarget,
        selection: Option<ClaudeLaunchModel>,
        files: Option<&Path>,
    ) -> Result<Self> {
        let (executable, cwd, profile_dir) = validate_create_target(&target)?;
        let fake_mode = test_create_helper_mode(&executable);
        Self::launch_stream(
            ClaudeLaunch {
                session_id: target.native_id,
                profile_identity: target.profile_identity.clone(),
                session_guard: target.profile_identity,
                executable,
                executable_identity: target.executable_identity,
                cwd,
                profile_dir,
                arguments: create_cli_arguments(target.native_id),
                expected_permission: None,
                selection,
                fake_mode,
            },
            files,
        )
        .await
    }

    async fn launch_stream(launch: ClaudeLaunch, files: Option<&Path>) -> Result<Self> {
        let ClaudeLaunch {
            session_id,
            profile_identity,
            session_guard,
            executable,
            executable_identity,
            cwd,
            profile_dir,
            arguments,
            expected_permission,
            selection,
            fake_mode,
        } = launch;
        let owner_generation = Uuid::new_v4();
        let cwd_identity = crate::directory_identity(&cwd)?;
        let scope =
            crate::model_scope(&profile_identity, &executable_identity, &cwd, &cwd_identity);
        let mut command = Command::new(&executable);
        if let Some(mode) = fake_mode.as_deref() {
            command
                .args([
                    "--exact",
                    "runtime::tests::fake_claude_helper",
                    "--ignored",
                    "--quiet",
                ])
                .env("BRIDGE_CLAUDE_TEST_MODE", mode)
                .env("BRIDGE_CLAUDE_TEST_SESSION_ID", session_id.to_string())
                .env("BRIDGE_CLAUDE_TEST_CWD", cwd.to_string_lossy().as_ref())
                .env(
                    "BRIDGE_CLAUDE_TEST_PERMISSION",
                    expected_permission.as_deref().unwrap_or("default"),
                );
        } else {
            command.args(arguments);
        }
        if let Some(selection) = &selection {
            ensure!(
                scope.as_ref().ok() == Some(&selection.scope),
                "Claude 新建模型目录已变化"
            );
            selection.apply(&mut command)?;
        }
        if let Some(files) = files {
            ensure!(cfg!(target_os = "linux") && files.is_absolute());
            bridge_platform::verified_path::directory_identity(files)?;
            ensure!(
                std::fs::read_dir(files)?.next().is_none(),
                "Claude 附件目录必须为空"
            );
            command.arg("--add-dir").arg(files);
        }
        command
            .current_dir(&cwd)
            .env("CLAUDE_CONFIG_DIR", &profile_dir)
            .stdin(Stdio::piped())
            .stdout(if fake_mode.is_some() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(if fake_mode.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);

        let mut child = command
            .spawn()
            .map_err(|_| anyhow!("unable to start the selected Claude CLI"))?;
        let mut input = match child.stdin.take() {
            Some(input) => input,
            None => {
                terminate_child(&mut child).await;
                return Err(anyhow!("Claude CLI input stream is unavailable"));
            }
        };
        let output: Box<dyn AsyncRead + Send + Unpin> = if fake_mode.is_some() {
            Box::new(
                child
                    .stderr
                    .take()
                    .ok_or_else(|| anyhow!("Claude CLI output stream is unavailable"))?,
            )
        } else {
            Box::new(
                child
                    .stdout
                    .take()
                    .ok_or_else(|| anyhow!("Claude CLI output stream is unavailable"))?,
            )
        };
        let mut output = BufReader::new(output);
        let handshake = timeout(HANDSHAKE_TIMEOUT, async {
            // Current CLIs emit system/init only after accepting the first prompt.
            // The control response proves the child PID and permissions. Its own
            // registration binds that PID and process generation to UUID and cwd.
            let request = Uuid::new_v4().to_string();
            let frame = json!({"type":"control_request", "request_id":request,
                "request":{"subtype":"initialize", "hooks":null}});
            write_json_line(&mut input, &frame).await?;
            let message = read_initialization(&mut output, session_id).await?;
            let expected = expected_permission.as_deref();
            let registered_pid = child.id().ok_or_else(|| anyhow!("Claude CLI exited"))?;
            let permission = initialize_permission(&message, &request, registered_pid, expected)?;
            let identity = SessionIdentity {
                session: session_id,
                cwd_identity,
                permission,
                owner: Registration {
                    registered_pid,
                    store: ClaudeCliStore::new(profile_dir, "local"),
                    profile_identity: profile_identity.clone(),
                    executable,
                    executable_identity,
                },
            };
            identity.verify_owner(&mut child).await?;
            let initialization = &message["response"]["response"];
            if let Some(selection) = selection {
                let settings = read_applied_settings(&mut input, &mut output).await?;
                selection.verify(initialization, &settings)?;
                identity.verify_owner(&mut child).await?;
            }
            let catalog = scope.ok().zip(sanitize_model_catalog(initialization).ok());
            Ok::<_, anyhow::Error>((
                identity,
                catalog,
                rename::supported(initialization),
                compact::supported(initialization),
                skills::catalog(&initialization["commands"], false),
            ))
        })
        .await;
        let (identity, creation_catalog, rename_supported, compact_supported, skills) =
            match handshake.unwrap_or_else(|_| Err(anyhow!("Claude CLI initialization timed out")))
            {
                Ok(identity) => identity,
                Err(error) => {
                    drop(input);
                    close_stream(&mut child).await;
                    return Err(error);
                }
            };

        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let state = Arc::new(Mutex::new(ClaudeRuntimeStatus::Idle));
        let (commands, receiver) = mpsc::channel(COMMAND_CAPACITY);
        let (compactions, last_compaction) = watch::channel(None);
        let (notice_updates, approval_notices) = watch::channel(Vec::new());
        let (selection, release_key) = watch::channel(Uuid::new_v4());
        let (skill_updates, skill_revision) =
            watch::channel(skills.as_ref().map(|_| Uuid::new_v4()));
        let event_sender = events.clone();
        let task_state = Arc::clone(&state);
        let permission_mode = identity.permission.clone();
        let task = tokio::spawn(async move {
            runtime_loop(RuntimeLoopContext {
                child,
                input,
                output,
                commands: receiver,
                selection,
                skills,
                skill_updates,
                compactions,
                notice_updates,
                events: event_sender,
                state: task_state,
                identity,
                owner_generation,
            })
            .await;
        });

        Ok(Self {
            session_id,
            release_key,
            skill_revision,
            permission_mode,
            owner_generation,
            profile_identity,
            session_guard,
            commands,
            events,
            state,
            task: Some(task),
            closed: false,
            settings_unconfirmed: AtomicBool::new(false),
            creation_catalog,
            rename_supported,
            compact_supported,
            last_compaction,
            approval_notices,
        })
    }

    fn matches_snapshot(&self, snapshot: &crate::ClaudeControlSnapshot) -> bool {
        self.session_id == snapshot.target.session.native_id
            && self.permission_mode == snapshot.target.session.permission_mode
            && self.profile_identity == snapshot.target.profile_identity
            && self
                .creation_catalog
                .as_ref()
                .is_some_and(|(project, _)| project == &snapshot.project)
    }

    pub fn creation_catalog(&self, scope: &[u8; 32]) -> Option<&ClaudeModelCatalog> {
        let (bound, catalog) = self.creation_catalog.as_ref()?;
        (scope == bound && self.status() == ClaudeRuntimeStatus::Idle).then_some(catalog)
    }

    pub fn permission_mode(&self) -> &str {
        &self.permission_mode
    }

    pub fn session_id(&self) -> Uuid {
        self.session_id
    }

    pub fn owner_generation(&self) -> Uuid {
        self.owner_generation
    }

    pub fn status(&self) -> ClaudeRuntimeStatus {
        *lock_status(&self.state)
    }

    /// Metadata only. The sender publishes withdrawals before status events;
    /// a closed or non-awaiting runtime cannot revive an old request.
    pub fn notification_request_ids(&self) -> Vec<Uuid> {
        if self.status() != ClaudeRuntimeStatus::ApprovalRequired
            || self.approval_notices.has_changed().is_err()
        {
            return Vec::new();
        }
        self.approval_notices.borrow().clone()
    }

    pub fn profile_identity(&self) -> &str {
        &self.profile_identity
    }

    pub fn session_guard(&self) -> &str {
        &self.session_guard
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ClaudeRuntimeEvent> {
        let state = lock_status(&self.state);
        let receiver = self.events.subscribe();
        let _ = self.events.send(ClaudeRuntimeEvent {
            session_id: self.session_id,
            owner_generation: self.owner_generation,
            status: *state,
        });
        drop(state);
        receiver
    }

    pub fn skill_revision(&self) -> Option<Uuid> {
        *self.skill_revision.borrow()
    }

    pub async fn session_skills(
        &self,
        snapshot: &crate::ClaudeControlSnapshot,
    ) -> Result<Vec<Skill>> {
        ensure!(
            self.matches_snapshot(snapshot),
            "Claude 会话或项目身份已变化"
        );
        let (response, result) = oneshot::channel();
        self.commands
            .send(RuntimeCommand::Skills { response })
            .await
            .map_err(|_| anyhow!("Claude CLI 已断开"))?;
        result.await?.context("Claude Skill 目录不可用")
    }

    pub async fn send_message(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        text: String,
        plugins: Vec<String>,
    ) -> Result<bool> {
        self.send_with_images(owner_generation, operation_uuid, text, plugins, Vec::new())
            .await
    }

    pub async fn send_with_images(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        text: String,
        plugins: Vec<String>,
        images: Vec<ClaudeImage>,
    ) -> Result<bool> {
        ensure!(
            images.len() <= 10
                && images.iter().map(|image| image.data.len()).sum::<usize>()
                    <= (100_usize * 1024 * 1024).div_ceil(3) * 4 + 40
        );
        if images.is_empty() || !text.is_empty() || !plugins.is_empty() {
            skills::validate_message(&text, &plugins)?;
        }
        self.send_prompt(
            owner_generation,
            operation_uuid,
            Prompt::Text {
                text,
                message_uuid: None,
                skill: plugins.into_iter().next(),
                images,
            },
        )
        .await
    }

    pub async fn send_text(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        text: &str,
    ) -> Result<()> {
        self.send_text_with_message_uuid(owner_generation, operation_uuid, None, text)
            .await
    }

    pub async fn send_text_with_message_uuid(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        message_uuid: Option<Uuid>,
        text: &str,
    ) -> Result<()> {
        crate::control::validate_text(text)?;
        ensure!(
            message_uuid.is_none_or(|message| !message.is_nil() && message != operation_uuid),
            "Claude message UUID is invalid"
        );
        self.send_prompt(
            owner_generation,
            operation_uuid,
            Prompt::Text {
                text: text.to_owned(),
                message_uuid,
                skill: None,
                images: Vec::new(),
            },
        )
        .await
        .map(|_| ())
    }

    async fn send_prompt(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        prompt: Prompt,
    ) -> Result<bool> {
        ensure!(
            !self.closed && owner_generation == self.owner_generation,
            "Claude runtime owner generation is no longer current"
        );
        ensure!(!operation_uuid.is_nil(), "Claude operation UUID is invalid");
        ensure!(
            !self.settings_unconfirmed.load(Ordering::Acquire),
            "请先刷新 Claude 模型设置，核对上一次切换结果"
        );
        let (response, result) = oneshot::channel();
        self.commands
            .send(RuntimeCommand::Send {
                owner_generation,
                operation_uuid,
                prompt,
                response,
            })
            .await
            .map_err(|_| anyhow!("Claude runtime is no longer available"))?;
        result
            .await
            .map_err(|_| anyhow!("Claude runtime send result is unknown"))?
            .map_err(|message| anyhow!(message))
    }

    pub async fn prompt_suggestion(&self, operation: Uuid) -> Option<ClaudeSuggestion> {
        if self.status() != ClaudeRuntimeStatus::Idle || self.permission_mode == "plan" {
            return None;
        }
        let (response, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::Suggestion {
                operation,
                response,
            })
            .ok()?;
        result.await.ok()?
    }

    pub async fn approvals(&self, owner_generation: Uuid) -> Result<Vec<ClaudeApproval>> {
        ensure!(
            !self.closed && owner_generation == self.owner_generation,
            "Claude runtime owner generation is no longer current"
        );
        let (response, result) = oneshot::channel();
        self.commands
            .send(RuntimeCommand::Approvals { response })
            .await
            .map_err(|_| anyhow!("Claude runtime is no longer available"))?;
        result
            .await
            .map_err(|_| anyhow!("Claude approval list is no longer available"))
    }

    /// False means preflight rejected the request before any write. A lost
    /// response after submission leaves the durable receipt unresolved.
    pub async fn respond(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        decision: ClaudeApprovalResponse,
    ) -> Result<bool> {
        if self.closed || owner_generation != self.owner_generation || operation_uuid.is_nil() {
            return Ok(false);
        }
        let (response, result) = oneshot::channel();
        if self
            .commands
            .send(RuntimeCommand::Respond {
                operation_uuid,
                decision,
                response,
            })
            .await
            .is_err()
        {
            return Ok(false);
        }
        result
            .await
            .map_err(|_| anyhow!("Claude approval result is unknown"))
    }

    pub async fn interrupt(&self, owner_generation: Uuid, operation_uuid: Uuid) -> Result<()> {
        ensure!(
            !self.closed && owner_generation == self.owner_generation,
            "Claude runtime owner generation is no longer current"
        );
        ensure!(!operation_uuid.is_nil(), "Claude operation UUID is invalid");
        let (response, result) = oneshot::channel();
        self.commands
            .send(RuntimeCommand::Interrupt {
                owner_generation,
                operation_uuid,
                release: None,
                response,
            })
            .await
            .map_err(|_| anyhow!("Claude runtime is no longer available"))?;
        result
            .await
            .map_err(|_| anyhow!("Claude interrupt result is unknown"))?
            .map_err(|message| anyhow!(message))
    }

    pub async fn list_models(&self, owner_generation: Uuid, operation_uuid: Uuid) -> Result<Value> {
        self.control(owner_generation, operation_uuid, ControlRequest::List)
            .await
    }

    async fn control(
        &self,
        owner_generation: Uuid,
        operation_uuid: Uuid,
        request: ControlRequest,
    ) -> Result<Value> {
        ensure!(
            !self.closed && owner_generation == self.owner_generation,
            "Claude runtime owner generation is no longer current"
        );
        ensure!(!operation_uuid.is_nil(), "Claude operation UUID is invalid");
        let (response, result) = oneshot::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let _cancel = CancelControlOnDrop(Arc::clone(&cancelled));
        self.commands
            .send(RuntimeCommand::Control {
                request,
                owner_generation,
                operation_uuid,
                cancelled,
                response,
            })
            .await
            .map_err(|_| anyhow!("Claude runtime is no longer available"))?;
        result
            .await
            .map_err(|_| anyhow!("Claude control result is unknown"))?
            .map_err(|message| anyhow!(message))
    }

    pub async fn close(&mut self) -> Result<()> {
        self.close_with_timeout(CLOSE_TIMEOUT).await
    }

    // A Gateway reader can still hold an Arc while logout is in progress.
    // The loop acknowledges Close only after the child has exited.
    pub async fn close_shared(runtime: Arc<Self>) -> Result<()> {
        match Arc::try_unwrap(runtime) {
            Ok(mut runtime) => runtime.close().await,
            Err(runtime) => timeout(CLOSE_TIMEOUT, Self::request_exit(&runtime.commands))
                .await
                .map_err(|_| anyhow!("Claude runtime cleanup timed out"))?
                .map_err(|_| anyhow!("Claude runtime close acknowledgement failed")),
        }
    }

    async fn request_exit(commands: &mpsc::Sender<RuntimeCommand>) -> Result<(), ()> {
        let (response, result) = oneshot::channel();
        commands
            .send(RuntimeCommand::Close { response })
            .await
            .map_err(|_| ())?;
        result.await.map_err(|_| ())
    }

    async fn close_with_timeout(&mut self, close_timeout: Duration) -> Result<()> {
        let already_closing = self.closed;
        self.closed = true;
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let _abort_on_cancel = AbortRuntimeOnDrop(task.abort_handle());
        let deadline = Instant::now() + close_timeout;
        let mut failure = None;
        if !already_closing {
            match timeout_at(deadline, Self::request_exit(&self.commands)).await {
                Ok(Ok(())) => {}
                Ok(Err(())) => failure = Some("Claude runtime close acknowledgement failed"),
                Err(_) => failure = Some("Claude runtime cleanup timed out"),
            }
        }
        let completed = if failure.is_none() {
            match timeout_at(deadline, &mut *task).await {
                Ok(result) => Some(result),
                Err(_) => {
                    failure = Some("Claude runtime cleanup timed out");
                    None
                }
            }
        } else {
            None
        };
        let completed = match completed {
            Some(result) => result,
            None => {
                task.abort();
                timeout(ABORT_JOIN_TIMEOUT, &mut *task)
                    .await
                    .map_err(|_| anyhow!("Claude runtime forced cleanup timed out"))?
            }
        };
        self.task.take();
        if let Err(error) = completed
            && !error.is_cancelled()
        {
            return Err(anyhow!("Claude runtime cleanup was interrupted"));
        }
        match failure {
            Some(message) => Err(anyhow!(message)),
            None => Ok(()),
        }
    }
}

impl Drop for ClaudeCliRuntime {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn validate_target(target: &ClaudeResumeTarget) -> Result<(PathBuf, PathBuf, PathBuf)> {
    ensure!(
        target.session.provider == "claude",
        "Claude session provider is invalid"
    );
    ensure!(
        target.session.backend == "cli",
        "Claude session backend is invalid"
    );
    ensure!(
        !target.session.archived,
        "Archived Claude sessions cannot be resumed"
    );
    ensure!(
        !target.session.archive_incomplete,
        "Incomplete Claude sessions cannot be resumed"
    );
    ensure!(
        target.session.permission_known && known_permission_mode(&target.session.permission_mode),
        "Claude session permission mode is unknown"
    );
    ensure!(
        valid_guard(&target.profile_identity) && valid_guard(&target.session_guard),
        "Claude resume guard is invalid"
    );
    ensure!(
        !target.session.native_id.is_nil(),
        "Claude session UUID is invalid"
    );
    let executable_identity = crate::executable_identity(&target.executable)
        .map_err(|_| anyhow!("selected Claude CLI executable identity is unavailable"))?;
    ensure!(
        executable_identity == target.executable_identity,
        "selected Claude CLI executable changed after preflight"
    );

    let executable = target
        .executable
        .canonicalize()
        .map_err(|_| anyhow!("selected Claude CLI executable is unavailable"))?;
    let cwd = target
        .cwd
        .canonicalize()
        .map_err(|_| anyhow!("Claude session working directory is unavailable"))?;
    let profile_dir = target
        .profile_dir
        .canonicalize()
        .map_err(|_| anyhow!("selected Claude profile is unavailable"))?;
    ensure!(
        executable.is_file(),
        "selected Claude CLI is not a regular file"
    );
    #[cfg(windows)]
    ensure!(
        executable
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe")),
        "selected Claude CLI must be a native Windows executable"
    );
    ensure!(cwd.is_dir(), "Claude session working directory is invalid");
    ensure!(profile_dir.is_dir(), "selected Claude profile is invalid");
    let saved_cwd = Path::new(&target.session.cwd)
        .canonicalize()
        .map_err(|_| anyhow!("Claude session working directory is unavailable"))?;
    ensure!(saved_cwd == cwd, "Claude session working directory changed");
    Ok((executable, cwd, profile_dir))
}

fn validate_create_target(target: &ClaudeCreateTarget) -> Result<(PathBuf, PathBuf, PathBuf)> {
    ensure!(!target.native_id.is_nil(), "Claude session UUID is invalid");
    ensure!(
        target.origin == "local",
        "only local Claude CLI sessions can be created"
    );
    ensure!(
        valid_guard(&target.profile_identity),
        "Claude profile identity is invalid"
    );
    let executable_identity = crate::executable_identity(&target.executable)
        .map_err(|_| anyhow!("selected Claude CLI executable identity is unavailable"))?;
    ensure!(
        executable_identity == target.executable_identity,
        "selected Claude CLI executable changed after preflight"
    );
    let executable = target
        .executable
        .canonicalize()
        .map_err(|_| anyhow!("selected Claude CLI executable is unavailable"))?;
    let cwd = target
        .cwd
        .canonicalize()
        .map_err(|_| anyhow!("Claude project directory is unavailable"))?;
    let profile_dir = target
        .profile_dir
        .canonicalize()
        .map_err(|_| anyhow!("selected Claude profile is unavailable"))?;
    ensure!(
        executable.is_file(),
        "selected Claude CLI is not a regular file"
    );
    #[cfg(windows)]
    ensure!(
        executable
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe")),
        "selected Claude CLI must be a native Windows executable"
    );
    ensure!(cwd.is_dir(), "Claude project directory is invalid");
    ensure!(profile_dir.is_dir(), "selected Claude profile is invalid");
    ensure!(
        crate::directory_identity(&cwd)? == target.cwd_identity
            && crate::directory_identity(&profile_dir)?
                == crate::directory_identity(&target.profile_dir)?,
        "Claude project directory changed after preflight"
    );
    Ok((executable, target.cwd.clone(), target.profile_dir.clone()))
}

fn cli_arguments(target: &ClaudeResumeTarget) -> Vec<OsString> {
    let session_id = target.session.native_id.to_string();
    let mut arguments: Vec<OsString> = [
        "-p",
        "--resume",
        session_id.as_str(),
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--replay-user-messages",
        "--setting-sources",
        "user,project,local",
        "--permission-mode",
        target.session.permission_mode.as_str(),
        "--permission-prompt-tool",
        "stdio",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if target.session.permission_mode == "bypassPermissions" {
        arguments.push("--allow-dangerously-skip-permissions".into());
    }
    if safe_model_identifier(&target.session.model) {
        arguments.push("--model".into());
        arguments.push(target.session.model.clone().into());
    }
    arguments
}

fn create_cli_arguments(session_id: Uuid) -> Vec<OsString> {
    let session_id = session_id.to_string();
    [
        "-p",
        "--session-id",
        &session_id,
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--replay-user-messages",
        "--setting-sources",
        "user,project,local",
        "--permission-prompt-tool",
        "stdio",
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

fn safe_model_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'/' | b'@')
        })
}

fn valid_guard(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn known_permission_mode(value: &str) -> bool {
    matches!(
        value,
        "default" | "acceptEdits" | "plan" | "dontAsk" | "auto" | "bypassPermissions"
    )
}

impl ClaudeLaunchModel {
    pub fn from_selection(selection: bridge_domain::CreationSelection, scope: [u8; 32]) -> Self {
        Self {
            model: selection.model,
            effort: selection.effort,
            manual_model: selection.manual_model,
            manual_effort: selection.manual_effort,
            scope,
        }
    }

    fn apply(&self, command: &mut Command) -> Result<()> {
        ensure!(safe_model_identifier(&self.model), "Claude 模型名称无效");
        command.arg("--model").arg(&self.model);
        if let Some(effort) = self.effort.as_deref() {
            if effort == "auto" {
                command.env("CLAUDE_CODE_EFFORT_LEVEL", "auto");
            } else {
                ensure!(
                    effort.len() <= 64
                        && effort.starts_with(|c: char| c.is_ascii_alphanumeric())
                        && effort
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
                    "Claude 思考强度无效"
                );
                command
                    .env_remove("CLAUDE_CODE_EFFORT_LEVEL")
                    .arg("--effort")
                    .arg(effort);
            }
        }
        Ok(())
    }

    fn verify(&self, initialization: &Value, settings: &Value) -> Result<()> {
        let catalog = sanitize_model_catalog(initialization)?;
        let row = catalog.models.iter().find(|row| row.id == self.model);
        ensure!(
            self.manual_model || row.is_some(),
            "Claude 模型已不在当前目录中"
        );
        let mut expected = self.model.as_str();
        if let Some(rows) = initialization["models"].as_array() {
            for item in rows.iter().filter(|item| item["value"] == self.model) {
                if let Some(resolved) = item["resolvedModel"].as_str() {
                    ensure!(
                        expected == self.model || expected == resolved,
                        "Claude 模型别名冲突"
                    );
                    expected = resolved;
                }
            }
        }
        let applied = &settings["applied"];
        ensure!(applied["model"] == expected, "Claude 未确认所选模型");
        if let Some(effort) = &self.effort {
            ensure!(
                row.is_none_or(|entry| entry.supports_effort != Some(false))
                    && (self.manual_effort
                        || row.is_some_and(|entry| entry.efforts.contains(effort))),
                "Claude 模型不支持此思考强度"
            );
            ensure!(
                models::confirms_effort(settings, effort),
                "Claude 未确认所选思考强度"
            );
        }
        Ok(())
    }
}

async fn read_applied_settings<R: AsyncBufRead + Unpin>(
    input: &mut ChildStdin,
    output: &mut R,
) -> Result<Value> {
    let request = Uuid::new_v4().to_string();
    let frame = json!({"type":"control_request", "request_id":request, "request":{"subtype":"get_settings"}});
    write_json_line(input, &frame).await?;
    let line = read_bounded_json_line(output, &mut Vec::new())
        .await?
        .ok_or_else(|| anyhow!("Claude CLI did not report its settings"))?;
    let mut message: Value =
        serde_json::from_slice(&line).map_err(|_| anyhow!("Claude CLI settings are invalid"))?;
    ensure!(
        message["type"] == "control_response"
            && message["response"]["request_id"] == request
            && message["response"]["subtype"] == "success",
        "Claude CLI settings were not acknowledged"
    );
    Ok(message["response"]["response"].take())
}

async fn read_initialization<R: AsyncBufRead + Unpin>(
    output: &mut R,
    session: Uuid,
) -> Result<Value> {
    // On resume the current CLI may publish its saved title before replying to
    // initialize. Never skip another session's event, a request or a reply.
    let mut saw_title = false;
    loop {
        let line = read_bounded_json_line(output, &mut Vec::new())
            .await?
            .context("Claude CLI closed during initialization")?;
        let message: Value = serde_json::from_slice(&line)
            .map_err(|_| anyhow!("Claude CLI returned an invalid handshake"))?;
        if message["type"] == "control_response" {
            return Ok(message);
        }
        ensure!(
            !saw_title
                && message["type"] == "system"
                && message["subtype"] == "session_title_changed"
                && message["session_id"] == session.to_string()
                && message.get("sessionId").is_none()
                && message["title"].is_string(),
            "Unexpected Claude event during initialization"
        );
        saw_title = true;
    }
}

fn initialize_permission(
    message: &Value,
    request: &str,
    pid: u32,
    expected: Option<&str>,
) -> Result<String> {
    let response = &message["response"];
    ensure!(
        message["type"] == "control_response"
            && response["subtype"] == "success"
            && response["request_id"] == request,
        "Claude CLI initialization was not acknowledged"
    );
    ensure!(
        response["pending_permission_requests"]
            .as_array()
            .is_some_and(Vec::is_empty)
            && response["pending_user_dialog_requests"]
                .as_array()
                .is_some_and(Vec::is_empty),
        "Claude CLI could not confirm an empty request queue"
    );
    let state = &response["response"];
    semver::Version::parse(handshake_string(state, "claude_code_version")?)?;
    sanitize_model_catalog(state)?;
    ensure!(
        state["pid"].as_u64() == Some(u64::from(pid)),
        "Claude CLI PID mismatch"
    );
    let work = &state["work_in_flight"];
    ensure!(
        state["session_state"] == "idle"
            && work["busy"] == false
            && work["background_tasks"] == 0
            && work["session_crons"] == 0,
        "Claude CLI could not confirm an idle session"
    );
    let permission = handshake_string(state, "current_permission_mode")?;
    ensure!(
        known_permission_mode(permission) && expected.is_none_or(|mode| mode == permission),
        "Claude permission mode did not match"
    );
    Ok(permission.to_owned())
}

fn verify_handshake_identity(
    message: &Value,
    expected_session_id: Uuid,
    cwd_identity: &str,
    expected_permission: Option<&str>,
) -> Result<String> {
    ensure!(message.get("type").and_then(Value::as_str) == Some("system"));
    ensure!(message.get("subtype").and_then(Value::as_str) == Some("init"));
    ensure!(
        message.get("sessionId").is_none() && message.get("permission_mode").is_none(),
        "旧版 Claude 握手字段"
    );
    let session = handshake_string(message, "session_id")?;
    let session_id =
        Uuid::parse_str(session).map_err(|_| anyhow!("Claude session UUID is invalid"))?;
    ensure!(
        session_id == expected_session_id,
        "Claude session UUID did not match"
    );
    let actual_cwd = handshake_string(message, "cwd")?;
    ensure!(
        Path::new(actual_cwd).is_absolute()
            && crate::directory_identity(Path::new(actual_cwd))? == cwd_identity,
        "Claude CLI working directory did not match"
    );
    let permission = handshake_string(message, "permissionMode")?;
    ensure!(
        known_permission_mode(permission),
        "Claude permission mode is invalid"
    );
    if let Some(expected_permission) = expected_permission {
        ensure!(
            permission == expected_permission,
            "Claude permission mode did not match"
        );
    }
    Ok(permission.to_owned())
}

fn handshake_string<'a>(message: &'a Value, key: &str) -> Result<&'a str> {
    message[key]
        .as_str()
        .context("Claude CLI handshake field is missing or invalid")
}

async fn read_bounded_json_line<R>(reader: &mut R, line: &mut Vec<u8>) -> Result<Option<Vec<u8>>>
where
    R: AsyncBufRead + Unpin,
{
    read_line_with_limit(reader, line, MAX_JSON_LINE_BYTES).await
}

async fn read_line_with_limit<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    // A command can win select! after part of this frame has been consumed.
    let mut content_len = line.len();
    loop {
        let buffer = reader
            .fill_buf()
            .await
            .map_err(|_| anyhow!("Claude CLI output could not be read"))?;
        if buffer.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            break;
        }
        let newline = buffer.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(buffer.len(), |index| index + 1);
        let body_take = if newline.is_some() { take - 1 } else { take };
        ensure!(
            content_len.saturating_add(body_take) <= limit,
            "Claude CLI JSONL line exceeds the size limit"
        );
        line.extend_from_slice(&buffer[..take]);
        content_len += body_take;
        let finished = newline.is_some();
        reader.consume(take);
        if finished {
            break;
        }
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(std::mem::take(line)))
}

async fn close_stream(child: &mut Child) {
    // EOF lets the CLI unregister itself before a subsequent resume.
    if !matches!(
        timeout(Duration::from_secs(2), child.wait()).await,
        Ok(Ok(_))
    ) {
        terminate_child(child).await;
    }
}

async fn terminate_child(child: &mut Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

fn lock_status(status: &Mutex<ClaudeRuntimeStatus>) -> MutexGuard<'_, ClaudeRuntimeStatus> {
    status
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn publish_status(
    state: &Mutex<ClaudeRuntimeStatus>,
    events: &broadcast::Sender<ClaudeRuntimeEvent>,
    session_id: Uuid,
    owner_generation: Uuid,
    status: ClaudeRuntimeStatus,
) {
    let mut current = lock_status(state);
    if *current == status && status != ClaudeRuntimeStatus::ApprovalRequired {
        return;
    }
    *current = status;
    let _ = events.send(ClaudeRuntimeEvent {
        session_id,
        owner_generation,
        status,
    });
}

struct RuntimeLoopContext {
    child: Child,
    input: ChildStdin,
    output: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    commands: mpsc::Receiver<RuntimeCommand>,
    skills: Option<Vec<Skill>>,
    skill_updates: watch::Sender<Option<Uuid>>,
    selection: watch::Sender<Uuid>,
    compactions: watch::Sender<Option<crate::control::Compaction>>,
    notice_updates: watch::Sender<Vec<Uuid>>,
    events: broadcast::Sender<ClaudeRuntimeEvent>,
    state: Arc<Mutex<ClaudeRuntimeStatus>>,
    identity: SessionIdentity,
    owner_generation: Uuid,
}

async fn runtime_loop(context: RuntimeLoopContext) {
    let RuntimeLoopContext {
        mut child,
        mut input,
        mut output,
        mut commands,
        mut skills,
        skill_updates,
        selection,
        compactions,
        notice_updates,
        events,
        state,
        identity,
        owner_generation,
    } = context;
    let session_id = identity.session;
    let mut partial_line = Vec::new();
    let mut echo_bytes = 0;
    let mut seen_operations = HashSet::new();
    let mut active_operation = None;
    let mut compacting: Option<compact::Pending> = None;
    let mut suggestion = SuggestionState::Empty;
    let planning = identity.permission == "plan";
    let mut approvals = Approvals::with_notices(notice_updates);
    let mut pending_interrupt: Option<PendingInterrupt> = None;
    let mut pending_control: Option<PendingControl> = None;
    loop {
        let interrupt_deadline = pending_interrupt
            .as_ref()
            .map(|pending| pending.deadline)
            .or_else(|| pending_control.as_ref().map(|pending| pending.deadline));
        tokio::select! {
            command = commands.recv() => {
                match command {
                    #[cfg(test)]
                    Some(RuntimeCommand::StallForTest { started }) => {
                        let _ = started.send(());
                        future::pending::<()>().await;
                    }
                    Some(RuntimeCommand::Skills { response }) => {
                        if !response.is_closed() && skills.is_some()
                            && *lock_status(&state) == ClaudeRuntimeStatus::Idle
                            && identity.verify_owner(&mut child).await.is_ok()
                        {
                            let _ = response.send(skills.clone());
                        } else {
                            let _ = response.send(None);
                        }
                    }
                    Some(RuntimeCommand::Suggestion { operation, response }) => {
                        let candidate = suggestion.get(operation);
                        if candidate.is_some() && !response.is_closed()
                            && *lock_status(&state) == ClaudeRuntimeStatus::Idle
                            && identity.verify_owner(&mut child).await.is_ok()
                        {
                            let _ = response.send(candidate.cloned());
                        } else {
                            let _ = response.send(None);
                        }
                    }
                    Some(RuntimeCommand::Approvals { response }) => {
                        if active_operation.is_none() || pending_interrupt.is_some() || approvals.is_empty() {
                            let _ = response.send(Vec::new());
                        } else if identity.verify_owner(&mut child).await.is_ok() {
                            let _ = response.send(approvals.snapshot());
                        }
                    }
                    Some(RuntimeCommand::Respond { operation_uuid, decision, response }) => {
                        if active_operation.is_none() || pending_interrupt.is_some()
                            || *lock_status(&state) != ClaudeRuntimeStatus::ApprovalRequired
                            || seen_operations.len() >= MAX_TRACKED_OPERATIONS
                            || seen_operations.contains(&operation_uuid) {
                            let _ = response.send(false);
                            continue;
                        }
                        if identity.verify_owner(&mut child).await.is_err() {
                            let _ = response.send(false);
                            publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                            terminate_child(&mut child).await;
                            break;
                        }
                        let Some(frame) = approvals.claim(decision) else {
                            let _ = response.send(false);
                            continue;
                        };
                        seen_operations.insert(operation_uuid);
                        if !matches!(timeout(INPUT_WRITE_TIMEOUT, write_json_line(&mut input, &frame)).await, Ok(Ok(()))) {
                            publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                            terminate_child(&mut child).await;
                            break;
                        }
                        publish_status(&state, &events, session_id, owner_generation, approvals.active_status());
                        let _ = response.send(true);
                    }
                    Some(RuntimeCommand::Send {
                        owner_generation: supplied_generation,
                        operation_uuid,
                        prompt,
                        response,
                    }) => {
                        if supplied_generation != owner_generation {
                            let _ = response.send(Err("Claude runtime owner generation is no longer current"));
                            continue;
                        }
                        if !matches!(*lock_status(&state), ClaudeRuntimeStatus::Idle) {
                            let _ = response.send(Err("Claude session is not idle"));
                            continue;
                        }
                        if pending_control.is_some() {
                            let _ = response.send(Err("Claude model catalog request is pending"));
                            continue;
                        }
                        if seen_operations.contains(&operation_uuid) {
                            let _ = response.send(Err("Claude operation UUID was already used"));
                            continue;
                        }
                        if seen_operations.len() >= MAX_TRACKED_OPERATIONS {
                            let _ = response.send(Err("Claude runtime operation guard is full"));
                            continue;
                        }
                        if identity.verify_owner(&mut child).await.is_err() {
                            let _ = response.send(Err("Claude CLI owner changed before dispatch"));
                            publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                            terminate_child(&mut child).await;
                            break;
                        }
                        let frame = match prompt {
                            Prompt::Compact => {
                                compacting = Some(compact::Pending::new(operation_uuid));
                                compactions.send_replace(None);
                                json!({"type":"user", "uuid":operation_uuid, "message":{"role":"user","content":"/compact"}})
                            }
                            Prompt::Text { mut text, message_uuid, skill, images } => {
                                if let Some(name) = skill {
                                    let Some(invocation) = skills.as_deref().and_then(|rows| skills::invocation(rows, &name, &text)) else {
                                        // Nothing was submitted. The caller can settle the receipt as rejected.
                                        let _ = response.send(Ok(false));
                                        continue;
                                    };
                                    text = invocation;
                                }
                                echo_bytes = images.iter().map(|image| image.data.len()).sum();
                                let mut content = Vec::with_capacity(images.len() + 1);
                                if !text.is_empty() {
                                    content.push(json!({"type":"text","text":text}));
                                }
                                content.extend(images.into_iter().map(ClaudeImage::into_block));
                                let mut message = json!({"type":"user", "message":{"role":"user"}});
                                message["message"]["content"] = Value::Array(content);
                                if let Some(id) = message_uuid {
                                    message["uuid"] = json!(id);
                                }
                                message
                            }
                        };
                        match timeout(INPUT_WRITE_TIMEOUT, write_frame(&mut input, &frame, MAX_JSON_LINE_BYTES + echo_bytes)).await {
                            Ok(Ok(())) => {
                                seen_operations.insert(operation_uuid);
                                active_operation = Some(operation_uuid);
                                selection.send_replace(Uuid::new_v4());
                                suggestion = SuggestionState::Empty;
                                publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Running);
                                let _ = response.send(Ok(true));
                            }
                            _ => {
                                publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                                let _ = response.send(Err("Claude send result is unknown"));
                                terminate_child(&mut child).await;
                                break;
                            }
                        }
                    }
                    Some(RuntimeCommand::Interrupt {
                        owner_generation: supplied_generation,
                        operation_uuid,
                        release,
                        response,
                    }) => {
                        if supplied_generation != owner_generation {
                            let _ = response.send(Err("Claude runtime owner generation is no longer current"));
                            continue;
                        }
                        if !matches!(*lock_status(&state), ClaudeRuntimeStatus::Running | ClaudeRuntimeStatus::ApprovalRequired) {
                            let _ = response.send(Err("Claude session has no interruptible operation"));
                            continue;
                        }
                        if seen_operations.contains(&operation_uuid) || operation_uuid.is_nil() {
                            let _ = response.send(Err("Claude operation UUID was already used"));
                            continue;
                        }
                        if seen_operations.len() >= MAX_TRACKED_OPERATIONS {
                            let _ = response.send(Err("Claude runtime operation guard is full"));
                            continue;
                        }
                        if pending_interrupt.is_some() {
                            let _ = response.send(Err("Claude interrupt is already pending"));
                            continue;
                        }
                        if identity.verify_owner(&mut child).await.is_err() {
                            let _ = response.send(Err("Claude CLI owner changed before interrupt"));
                            if release.is_some() {
                                continue;
                            }
                            publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                            terminate_child(&mut child).await;
                            break;
                        }
                        if release.as_ref().is_some_and(|guard| !guard.valid(&selection)) {
                            let _ = response.send(Err("Claude release selection is no longer current"));
                            continue;
                        }
                        let request_id = loop {
                            let request_id = Uuid::new_v4();
                            if request_id != operation_uuid {
                                break request_id;
                            }
                        };
                        let frame = json!({
                            "type":"control_request",
                            "request_id":request_id.to_string(),
                            "request":{"subtype":"interrupt"}
                        });
                        match timeout(INPUT_WRITE_TIMEOUT, write_json_line(&mut input, &frame)).await {
                            Ok(Ok(())) => {
                                seen_operations.insert(operation_uuid);
                                pending_interrupt = Some(PendingInterrupt {
                                    request_id,
                                    release: release.is_some(),
                                    response,
                                    deadline: Instant::now() + INTERRUPT_TIMEOUT,
                                });
                                publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Interrupting);
                            }
                            _ => {
                                let _ = response.send(Err("Claude interrupt result is unknown"));
                                if release.is_some() {
                                    publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Interrupting);
                                    continue;
                                }
                                publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                                terminate_child(&mut child).await;
                                break;
                            }
                        }
                    }
                    Some(RuntimeCommand::Control {
                        request,
                        owner_generation: supplied_generation,
                        operation_uuid,
                        cancelled,
                        response,
                    }) => {
                        if pending_control
                            .as_ref()
                            .is_some_and(|pending| pending.cancelled.load(Ordering::Acquire))
                        {
                            let _ = pending_control.take();
                        }
                        if cancelled.load(Ordering::Acquire) {
                            continue;
                        }
                        if supplied_generation != owner_generation {
                            let _ = response.send(Err("Claude runtime owner generation is no longer current"));
                            continue;
                        }
                        if !matches!(*lock_status(&state), ClaudeRuntimeStatus::Idle) {
                            let _ = response.send(Err("Claude session is not idle"));
                            continue;
                        }
                        if seen_operations.contains(&operation_uuid) {
                            let _ = response.send(Err("Claude operation UUID was already used"));
                            continue;
                        }
                        if seen_operations.len() >= MAX_TRACKED_OPERATIONS {
                            let _ = response.send(Err("Claude runtime operation guard is full"));
                            continue;
                        }
                        if pending_control.is_some() || pending_interrupt.is_some() {
                            let _ = response.send(Err("Claude control request is already pending"));
                            continue;
                        }
                        if identity.verify_owner(&mut child).await.is_err() {
                            let _ = response.send(Err("Claude CLI owner changed before control request"));
                            continue;
                        }
                        let request_id = loop {
                            let request_id = Uuid::new_v4();
                            if request_id != operation_uuid {
                                break request_id;
                            }
                        };
                        let empty_ack = matches!(request, ControlRequest::Effort(_) | ControlRequest::Rename { .. });
                        if request.changes_settings() {
                            suggestion = SuggestionState::Empty;
                        }
                        let frame = json!({
                            "type":"control_request",
                            "request_id":request_id.to_string(),
                            "request":request.frame()
                        });
                        match timeout(INPUT_WRITE_TIMEOUT, write_json_line(&mut input, &frame)).await {
                            Ok(Ok(())) => {
                                seen_operations.insert(operation_uuid);
                                pending_control = Some(PendingControl {
                                    request_id,
                                    empty_ack,
                                    cancelled,
                                    response,
                                    deadline: Instant::now() + CONTROL_REQUEST_TIMEOUT,
                                });
                            }
                            _ => {
                                publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                                let _ = response.send(Err("Claude control result is unknown"));
                                terminate_child(&mut child).await;
                                break;
                            }
                        }
                    }
                    Some(RuntimeCommand::Release { guard, dispatch, interrupted, response }) => {
                        if active_operation.is_some() || pending_control.is_some() || pending_interrupt.is_some()
                            || !approvals.is_empty() || *lock_status(&state) != ClaudeRuntimeStatus::Idle
                            || identity.verify_owner(&mut child).await.is_err() || !guard.valid(&selection)
                        {
                            let _ = response.send(bridge_domain::cli_release::Status::Failed);
                            continue;
                        }
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Closing);
                        drop(input);
                        drop(dispatch);
                        let status = release::wait_for_exit(&mut child, output, &identity, interrupted).await;
                        let _ = response.send(status);
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Exited);
                        break;
                    }
                    Some(RuntimeCommand::Close { response }) => {
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Closing);
                        if let Some(pending) = pending_interrupt.take() {
                            let _ = pending.response.send(Err("Claude runtime closed before interrupt confirmation"));
                        }
                        if let Some(pending) = pending_control.take() {
                            let _ = pending.response.send(Err("Claude runtime closed before model catalog confirmation"));
                        }
                        drop(input);
                        close_stream(&mut child).await;
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Exited);
                        let _ = response.send(());
                        break;
                    }
                    None => {
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Closing);
                        if let Some(pending) = pending_interrupt.take() {
                            let _ = pending.response.send(Err("Claude runtime closed before interrupt confirmation"));
                        }
                        if let Some(pending) = pending_control.take() {
                            let _ = pending.response.send(Err("Claude runtime closed before model catalog confirmation"));
                        }
                        drop(input);
                        terminate_child(&mut child).await;
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Exited);
                        break;
                    }
                }
            }
            line = read_line_with_limit(&mut output, &mut partial_line, MAX_JSON_LINE_BYTES + echo_bytes) => {
                match line {
                    Ok(Some(line)) => {
                        let message: Value = match serde_json::from_slice(&line) {
                            Ok(message) => message,
                            Err(_) => {
                                publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                                if let Some(pending) = pending_interrupt.take() {
                                    let _ = pending.response.send(Err("Claude interrupt result is unknown"));
                                }
                                if let Some(pending) = pending_control.take() {
                                    let _ = pending.response.send(Err("Claude control result is unknown"));
                                }
                                terminate_child(&mut child).await;
                                break;
                            }
                        };
                        // --replay-user-messages may echo the just-sent image bytes once.
                        // Control frames and model events retain their original limit.
                        if !identity.matches_event(&message) || (line.len() > MAX_JSON_LINE_BYTES && message["type"] != "user") {
                            publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                            terminate_child(&mut child).await;
                            break;
                        }
                        if let Some(pending) = compacting.as_mut() {
                            pending.observe(&message, session_id);
                        }
                        match message.get("type").and_then(Value::as_str) {
                            Some("system") if message["subtype"] == "commands_changed" => {
                                skills = skills::updated(&message, session_id);
                                skill_updates.send_replace(skills.as_ref().map(|_| Uuid::new_v4()));
                                let _ = events.send(ClaudeRuntimeEvent {
                                    session_id, owner_generation, status: *lock_status(&state),
                                });
                            }
                            Some("system") if message["subtype"] == "status" && message.get("permissionMode").is_some() => {
                                suggestion = SuggestionState::Empty;
                            }
                            Some("user") => {
                                echo_bytes = 0;
                                suggestion = SuggestionState::Empty;
                            }
                            Some("assistant") => {
                                suggestion = SuggestionState::reply(&message);
                            }
                            Some("prompt_suggestion") => {
                                if !planning && *lock_status(&state) == ClaudeRuntimeStatus::Idle
                                    && suggestion.receive(&message)
                                {
                                    let _ = events.send(ClaudeRuntimeEvent {
                                        session_id, owner_generation, status: ClaudeRuntimeStatus::Idle,
                                    });
                                }
                            }
                            Some("control_request") => {
                                suggestion = SuggestionState::Empty;
                                if *lock_status(&state) == ClaudeRuntimeStatus::Interrupted {
                                    continue;
                                }
                                if active_operation.is_some() && !approvals.insert(&message) {
                                    publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                                    terminate_child(&mut child).await;
                                    break;
                                }
                                if pending_interrupt.is_none() {
                                    publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::ApprovalRequired);
                                }
                            }
                            Some("control_cancel_request") => {
                                if message["request_id"].as_str().is_some_and(|id| approvals.cancel(id)) && pending_interrupt.is_none() {
                                    publish_status(&state, &events, session_id, owner_generation, approvals.active_status());
                                }
                            }
                            Some("control_response") => {
                                let response_id = message.pointer("/response/request_id").and_then(Value::as_str);
                                if let (Some(pending), Some(response_id)) = (pending_interrupt.as_ref(), response_id)
                                    && response_id == pending.request_id.to_string()
                                {
                                    let succeeded = message["response"]["subtype"] == "success"
                                        && message["response"]["response"]["still_queued"].as_array().is_some_and(Vec::is_empty);
                                    let pending = pending_interrupt.take().expect("pending interrupt exists");
                                    if succeeded {
                                        approvals.clear();
                                        let status = if active_operation.is_some() {
                                            ClaudeRuntimeStatus::Interrupted
                                        } else {
                                            ClaudeRuntimeStatus::Idle
                                        };
                                        publish_status(&state, &events, session_id, owner_generation, status);
                                        let _ = pending.response.send(Ok(()));
                                    } else {
                                        publish_status(&state, &events, session_id, owner_generation, approvals.active_status());
                                        let _ = pending.response.send(Err("Claude CLI rejected the interrupt request"));
                                    }
                                }
                                if let (Some(pending), Some(response_id)) = (pending_control.as_ref(), response_id)
                                    && response_id == pending.request_id.to_string()
                                {
                                    let pending = pending_control.take().expect("pending control exists");
                                    let idle = *lock_status(&state) == ClaudeRuntimeStatus::Idle;
                                    let succeeded = idle && message["response"]["subtype"] == "success"
                                        && (message["response"]["response"].is_object()
                                            || (pending.empty_ack && message["response"].get("response").is_none()))
                                        && identity.verify_owner(&mut child).await.is_ok();
                                    if succeeded {
                                        let value = message["response"]["response"].clone();
                                        let _ = pending.response.send(Ok(value));
                                    } else {
                                        let _ = pending.response.send(Err("Claude CLI did not confirm the control request"));
                                    }
                                }
                            }
                            Some("result") => {
                                echo_bytes = 0;
                                let complete = pending_interrupt.is_none() && approvals.is_empty()
                                    && *lock_status(&state) == ClaudeRuntimeStatus::Running;
                                if let Some(pending) = compacting.take() {
                                    suggestion = SuggestionState::Empty;
                                    if complete {
                                        compactions.send_replace(pending.finish(&message, session_id));
                                    }
                                } else {
                                    suggestion.finish(&message, active_operation.filter(|_| complete));
                                }
                                approvals.clear();
                                active_operation = None;
                                if pending_interrupt.is_none() {
                                    publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Idle);
                                }
                            }
                            _ => {}
                        }
                    }
                    Ok(None) => {
                        if let Some(pending) = pending_interrupt.take() {
                            let _ = pending.response.send(Err("Claude runtime exited before interrupt confirmation"));
                        }
                        if let Some(pending) = pending_control.take() {
                            let _ = pending.response.send(Err("Claude runtime exited before model catalog confirmation"));
                        }
                        let _ = child.wait().await;
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Exited);
                        break;
                    }
                    Err(_) => {
                        if let Some(pending) = pending_interrupt.take() {
                            let _ = pending.response.send(Err("Claude CLI output exceeded protocol limits"));
                        }
                        if let Some(pending) = pending_control.take() {
                            let _ = pending.response.send(Err("Claude CLI output exceeded protocol limits"));
                        }
                        publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                        terminate_child(&mut child).await;
                        break;
                    }
                }
            }
            _ = wait_for_control_cancel(pending_control.as_ref().map(|pending| Arc::clone(&pending.cancelled))) => {
                let _ = pending_control.take();
            }
            _ = wait_for_interrupt(interrupt_deadline) => {
                let abort_after_timeout = pending_interrupt.as_ref().is_some_and(|pending| !pending.release);
                if let Some(pending) = pending_interrupt.take() {
                    let _ = pending.response.send(Err("Claude interrupt confirmation timed out"));
                }
                if let Some(pending) = pending_control.take() {
                    let _ = pending.response.send(Err("Claude model catalog confirmation timed out"));
                }
                if abort_after_timeout {
                    publish_status(&state, &events, session_id, owner_generation, ClaudeRuntimeStatus::Failed);
                    terminate_child(&mut child).await;
                    break;
                }
            }
        }
    }
    if let Some(pending) = pending_interrupt.take() {
        let _ = pending
            .response
            .send(Err("Claude runtime exited before interrupt confirmation"));
    }
    if let Some(pending) = pending_control.take() {
        let _ = pending.response.send(Err(
            "Claude runtime exited before model catalog confirmation",
        ));
    }
}

async fn wait_for_interrupt(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => future::pending::<()>().await,
    }
}

async fn wait_for_control_cancel(cancelled: Option<Arc<AtomicBool>>) {
    let Some(cancelled) = cancelled else {
        return future::pending::<()>().await;
    };
    while !cancelled.load(Ordering::Acquire) {
        sleep(Duration::from_millis(10)).await;
    }
}

async fn write_json_line(input: &mut ChildStdin, message: &Value) -> Result<()> {
    write_frame(input, message, MAX_JSON_LINE_BYTES).await
}

async fn write_frame(input: &mut ChildStdin, message: &Value, limit: usize) -> Result<()> {
    let mut frame = serde_json::to_vec(message)
        .map_err(|_| anyhow!("Claude input frame could not be encoded"))?;
    ensure!(
        frame.len() <= limit,
        "Claude input frame exceeds the size limit"
    );
    frame.push(b'\n');
    input
        .write_all(&frame)
        .await
        .map_err(|_| anyhow!("Claude input frame could not be written"))?;
    input
        .flush()
        .await
        .map_err(|_| anyhow!("Claude input frame could not be flushed"))
}

#[cfg(test)]
fn test_helper_mode(executable: &Path, target: &ClaudeResumeTarget) -> Option<String> {
    let current = std::env::current_exe().ok()?.canonicalize().ok()?;
    if executable != current {
        return None;
    }
    target
        .session
        .title
        .strip_prefix("runtime-test:")
        .map(str::to_owned)
}

#[cfg(test)]
fn test_create_helper_mode(executable: &Path) -> Option<String> {
    let current = std::env::current_exe().ok()?.canonicalize().ok()?;
    (executable == current).then(|| "create".to_owned())
}

#[cfg(not(test))]
fn test_helper_mode(_: &Path, _: &ClaudeResumeTarget) -> Option<String> {
    None
}

#[cfg(not(test))]
fn test_create_helper_mode(_: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{BufRead, Write},
        sync::mpsc as std_mpsc,
    };
    use tempfile::TempDir;
    use tokio::time::sleep;

    const SESSION_ID: &str = "00000000-0000-4000-8000-000000000241";

    #[test]
    #[ignore]
    fn fake_claude_helper() {
        if let Err(error) = fake_claude_server() {
            eprintln!("fake Claude CLI failed: {error}");
            std::process::exit(71);
        }
    }

    fn fake_claude_server() -> std::io::Result<()> {
        let mode = std::env::var("BRIDGE_CLAUDE_TEST_MODE").map_err(std::io::Error::other)?;
        let session_id =
            std::env::var("BRIDGE_CLAUDE_TEST_SESSION_ID").map_err(std::io::Error::other)?;
        let cwd = std::env::var("BRIDGE_CLAUDE_TEST_CWD").map_err(std::io::Error::other)?;
        let permission =
            std::env::var("BRIDGE_CLAUDE_TEST_PERMISSION").map_err(std::io::Error::other)?;
        let profile = std::env::var("CLAUDE_CONFIG_DIR").map_err(std::io::Error::other)?;
        let mut init = String::new();
        std::io::stdin().read_line(&mut init)?;
        let request: Value = serde_json::from_str(&init)?;
        assert_eq!(request["type"], "control_request");
        assert_eq!(request["request"]["subtype"], "initialize");
        let mut stdout = std::io::BufWriter::new(std::io::stderr().lock());
        if mode == "oversized" {
            stdout.write_all(&vec![b'x'; MAX_JSON_LINE_BYTES + 1])?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
            return Ok(());
        }

        let mut actual_session = session_id;
        let mut actual_cwd = cwd.clone();
        let mut actual_permission = permission;
        if mode == "bad-session" {
            actual_session = "00000000-0000-4000-8000-000000000242".into();
        } else if mode == "bad-cwd" {
            actual_cwd = Path::new(&cwd)
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_string_lossy()
                .into_owned();
        } else if mode == "bad-permission" {
            actual_permission = "plan".into();
        }
        let pid = std::process::id();
        let registry = Path::new(&profile).join("sessions");
        fs::create_dir_all(&registry)?;
        let (token, domain) = bridge_platform::test_process_generation();
        fs::write(
            registry.join(format!("{pid}.json")),
            serde_json::to_vec(&json!({
                "pid":pid, "sessionId":actual_session, "cwd":actual_cwd, "procStart":token, "pidDomain":domain
            }))?,
        )?;
        let response = if mode == "old-init" {
            json!({"type":"system","subtype":"init","session_id":actual_session,
                "cwd":actual_cwd,"permissionMode":actual_permission})
        } else {
            json!({"type":"control_response", "response":{
                "subtype":"success", "request_id":request["request_id"], "pending_permission_requests":[],
                "pending_user_dialog_requests":[], "response":{
                    "pid":pid,"current_permission_mode":actual_permission,"session_state":"idle",
                    "claude_code_version":"2.1.358","models":[],
                    "work_in_flight":{"busy":false,"background_tasks":0,"session_crons":0}
                }
            }})
        };
        writeln!(stdout, "{response}")?;
        stdout.flush()?;

        if mode == "approval" {
            writeln!(
                stdout,
                "{}",
                json!({
                    "type":"control_request",
                    "request_id":"approval-17",
                    "request":{"subtype":"can_use_tool","tool_name":"Read","input":{"file_path":"/private/example"}}
                })
            )?;
            stdout.flush()?;
            let (sender, receiver) = std_mpsc::channel();
            std::thread::spawn(move || {
                let stdin = std::io::stdin();
                let mut line = String::new();
                let result = stdin.lock().read_line(&mut line).map(|count| (count, line));
                let _ = sender.send(result);
            });
            if let Ok(Ok((count, line))) = receiver.recv_timeout(Duration::from_millis(300))
                && count > 0
            {
                let _ = fs::write(
                    Path::new(&profile).join("unexpected-control-response"),
                    line,
                );
            }
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }

        if mode == "drop" {
            let marker = Path::new(&profile).join("heartbeat");
            let mut counter = 0u64;
            loop {
                fs::write(&marker, counter.to_string())?;
                counter = counter.wrapping_add(1);
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        let mut line = String::new();
        while input.read_line(&mut line)? > 0 {
            let message: Value = serde_json::from_str(&line)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            match message.get("type").and_then(Value::as_str) {
                Some("user") => {
                    let text = message
                        .pointer("/message/content/0/text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if mode == "send" && text != "hello rust" {
                        return Err(std::io::Error::other(
                            "user frame did not contain one text block",
                        ));
                    }
                    if mode == "send" {
                        writeln!(stdout, "{}", json!({"type":"result","is_error":false}))?;
                        stdout.flush()?;
                    }
                    if mode == "suggestion" {
                        let answer = json!({"type":"assistant","uuid":Uuid::new_v4(),"session_id":actual_session,
                            "message":{"role":"assistant","content":"answer","stop_reason":"end_turn"}});
                        let result = json!({"type":"result","session_id":actual_session,"is_error":text != "first"});
                        let suggestion = json!({"type":"prompt_suggestion","session_id":actual_session,"suggestion":"private draft"});
                        writeln!(stdout, "{answer}\n{result}\n{suggestion}")?;
                        stdout.flush()?;
                    }
                    if mode == "approval-flow" {
                        for id in ["one", "cancelled", "three"] {
                            writeln!(
                                stdout,
                                "{}",
                                json!({"type":"control_request","request_id":id,
                                "request":{"subtype":"can_use_tool","tool_name":"Read","input":{"file_path":id}}})
                            )?;
                        }
                        writeln!(
                            stdout,
                            "{}",
                            json!({"type":"control_cancel_request","request_id":"cancelled"})
                        )?;
                        stdout.flush()?;
                    }
                    if mode == "changed-session" {
                        writeln!(
                            stdout,
                            "{}",
                            json!({"type":"result","session_id":Uuid::new_v4()})
                        )?;
                        stdout.flush()?;
                    }
                    if mode == "create" {
                        fs::write(Path::new(&profile).join("creation-user-frame"), &line)?;
                        writeln!(stdout, "{}", json!({"type":"result","is_error":false}))?;
                        stdout.flush()?;
                    }
                }
                Some("control_response") if mode == "approval-flow" => {
                    let response = &message["response"];
                    assert_eq!(response["subtype"], "success");
                    match response["request_id"].as_str() {
                        Some("one") => assert_eq!(
                            response["response"],
                            json!({"behavior":"allow","updatedInput":{"file_path":"one"}})
                        ),
                        Some("three") => {
                            assert_eq!(response["response"]["behavior"], "deny");
                            writeln!(stdout, "{}", json!({"type":"result","is_error":false}))?;
                            stdout.flush()?;
                        }
                        _ => panic!("unexpected approval"),
                    }
                }
                Some("control_request") => {
                    let subtype = message.pointer("/request/subtype").and_then(Value::as_str);
                    let request_id = message
                        .get("request_id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| std::io::Error::other("interrupt request id missing"))?;
                    if subtype == Some("set_model") && mode == "changed-permission" {
                        let changed = json!({"type":"system","subtype":"status", "session_id":actual_session,
                            "permissionMode":"default"});
                        let reply = json!({"type":"control_response","response":{"subtype":"success",
                            "request_id":request_id,"response":{"model":"test-model"}}});
                        writeln!(stdout, "{changed}\n{reply}")?;
                        stdout.flush()?;
                        line.clear();
                        continue;
                    }
                    if subtype == Some("list_models")
                        && matches!(mode.as_str(), "models" | "models-cancel")
                    {
                        fs::write(Path::new(&profile).join("model-request-id"), request_id)?;
                        if mode == "models-cancel" {
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        writeln!(
                            stdout,
                            "{}",
                            json!({
                                "type":"control_response",
                                "response":{
                                    "subtype":"success",
                                    "request_id":request_id,
                                    "response":{"models":[
                                        {"value":"default","displayName":"Default","resolvedModel":"claude-sonnet-4-5","supportedEffortLevels":["low","high"],"supportsEffort":true},
                                        {"value":"haiku","displayName":"Haiku","resolvedModel":"claude-haiku-4-5","supportedEffortLevels":[],"supportsEffort":false},
                                        {"value":"secret","displayName":"Secret","resolvedModel":"private-route","description":"do-not-project"}
                                    ],"accessToken":"do-not-project"}
                                }
                            })
                        )?;
                        stdout.flush()?;
                        line.clear();
                        continue;
                    }
                    if subtype != Some("interrupt") {
                        return Err(std::io::Error::other("unexpected control request"));
                    }
                    if mode == "interrupt" {
                        fs::write(Path::new(&profile).join("interrupt-request-id"), request_id)?;
                    }
                    writeln!(
                        stdout,
                        "{}",
                        json!({"type":"control_response","response":{"subtype":"success","request_id":request_id,
                            "response":{"still_queued":[]}}})
                    )?;
                    stdout.flush()?;
                }
                _ => return Err(std::io::Error::other("unexpected input frame")),
            }
            line.clear();
        }
        if mode == "slow-release" {
            // Outlast the host shutdown path's 2s deadline. A normal release
            // must wait for the CLI to finish unregistering itself.
            std::thread::sleep(Duration::from_millis(2300));
            fs::remove_file(registry.join(format!("{pid}.json")))?;
        }
        Ok(())
    }

    fn fake_target(root: &TempDir, mode: &str) -> ClaudeResumeTarget {
        let profile_dir = root.path().join("claude-profile");
        let cwd = root.path().join("project");
        fs::create_dir_all(&profile_dir).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        let profile_dir = profile_dir.canonicalize().unwrap();
        let cwd = cwd.canonicalize().unwrap();
        let executable = std::env::current_exe().unwrap();
        let executable_identity = crate::executable_identity(&executable).unwrap();
        let profile_identity = fake_profile_identity(&profile_dir);
        ClaudeResumeTarget {
            session: crate::ClaudeSession {
                id: "test-session".into(),
                native_id: Uuid::parse_str(SESSION_ID).unwrap(),
                provider: "claude".into(),
                backend: "cli".into(),
                mode: "cli".into(),
                host: "local".into(),
                title: format!("runtime-test:{mode}"),
                cwd: cwd.to_string_lossy().into_owned(),
                model: "test-model".into(),
                context_usage: None,
                permission_mode: "default".into(),
                permission_known: true,
                updated_at: 1.0,
                archived: false,
                archive_incomplete: false,
                origin: "test".into(),
                capabilities: crate::ClaudeCapabilities {
                    send: false,
                    stop: false,
                    queue: false,
                    steer: false,
                    resume: false,
                    models: false,
                    permissions: false,
                    attachments: false,
                    skills: false,
                },
                access: crate::ClaudeAccess {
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
                },
            },
            profile_dir,
            executable,
            executable_identity,
            cwd,
            profile_identity,
            session_guard: "b".repeat(64),
        }
    }

    fn fake_profile_identity(profile: &Path) -> String {
        fs::write(profile.join(".credentials.json"), "fixture").unwrap();
        ClaudeCliStore::new(profile, "local")
            .profile_identity()
            .unwrap()
    }

    #[tokio::test]
    async fn only_current_session_title_can_precede_initialization() -> Result<()> {
        let session = Uuid::new_v4();
        let title = json!({"type":"system", "subtype":"session_title_changed", "session_id":session, "title":"Title"});
        let response = json!({"type":"control_response","response":{"request_id":"init"}});
        let stream = format!("{title}\n{response}\n");
        assert_eq!(
            read_initialization(&mut stream.as_bytes(), session).await?,
            response
        );
        assert!(
            read_initialization(&mut stream.as_bytes(), Uuid::new_v4())
                .await
                .is_err()
        );
        for other in [
            title.clone(),
            json!({"type":"control_request"}),
            json!({"type":"system","subtype":"init"}),
        ] {
            let stream = format!("{title}\n{other}\n{response}\n");
            assert!(
                read_initialization(&mut stream.as_bytes(), session)
                    .await
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn initialize_requires_the_exact_child_permissions_and_idle_state() {
        let frame = json!({"type":"control_response", "response":{
            "subtype":"success", "request_id":"init", "pending_permission_requests":[],
            "pending_user_dialog_requests":[], "response":{
                "pid":7,"current_permission_mode":"plan","session_state":"idle",
                "claude_code_version":"2.1.358","models":[],
                "work_in_flight":{"busy":false,"background_tasks":0,"session_crons":0}
            }
        }});
        let verify = |message: &Value| initialize_permission(message, "init", 7, Some("plan"));
        assert_eq!(verify(&frame).unwrap(), "plan");
        for (path, value) in [
            ("/response/subtype", json!("error")),
            ("/response/request_id", json!("other")),
            ("/response/pending_permission_requests", Value::Null),
            ("/response/pending_permission_requests", json!([{}])),
            ("/response/pending_user_dialog_requests", json!([{}])),
            ("/response/pending_user_dialog_requests", Value::Null),
            ("/response/response/models", json!([{"value":"default"}])),
            ("/response/response/pid", json!(8)),
            (
                "/response/response/current_permission_mode",
                json!("default"),
            ),
            ("/response/response/session_state", json!("running")),
            ("/response/response/work_in_flight/busy", json!(true)),
            (
                "/response/response/work_in_flight/background_tasks",
                json!(1),
            ),
            ("/response/response/work_in_flight/session_crons", json!(1)),
        ] {
            let mut changed = frame.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(verify(&changed).is_err(), "{path}");
        }
        for version in ["2.1.357", "2.0.0", "3.0.0-beta.1"] {
            let mut changed = frame.clone();
            changed["response"]["response"]["claude_code_version"] = json!(version);
            assert_eq!(verify(&changed).unwrap(), "plan", "{version}");
        }
    }

    #[test]
    fn cli_arguments_keep_stream_contract_and_gate_dangerous_permission_flag() {
        let root = TempDir::new().unwrap();
        let mut target = fake_target(&root, "send");
        target.session.model = "claude-sonnet-4-5".into();
        let arguments = cli_arguments(&target)
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        for expected in [
            "-p",
            "--resume",
            "--input-format",
            "stream-json",
            "--output-format",
            "--replay-user-messages",
            "--setting-sources",
            "user,project,local",
            "--permission-mode",
            "default",
            "--permission-prompt-tool",
            "stdio",
            "--model",
            "claude-sonnet-4-5",
        ] {
            assert!(arguments.iter().any(|argument| argument == expected));
        }
        assert!(
            !arguments
                .iter()
                .any(|argument| argument == "--allow-dangerously-skip-permissions")
        );

        target.session.permission_mode = "bypassPermissions".into();
        target.session.model = "--unsafe-value".into();
        let arguments = cli_arguments(&target)
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            arguments
                .iter()
                .any(|argument| argument == "--allow-dangerously-skip-permissions")
        );
        assert!(!arguments.iter().any(|argument| argument == "--model"));
    }

    #[test]
    fn create_arguments_use_a_new_session_without_resume_or_permission_override() {
        let session = Uuid::new_v4();
        let arguments = create_cli_arguments(session)
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            arguments
                .windows(2)
                .any(|pair| { pair == ["--session-id", session.to_string().as_str()] })
        );
        assert!(
            arguments
                .iter()
                .any(|argument| argument == "--input-format")
        );
        assert!(arguments.iter().any(|argument| argument == "stream-json"));
        assert!(!arguments.iter().any(|argument| argument == "--resume"));
        assert!(
            !arguments
                .iter()
                .any(|argument| argument == "--permission-mode")
        );
        assert!(
            !arguments
                .iter()
                .any(|argument| argument == "--dangerously-skip-permissions")
        );
    }

    #[tokio::test]
    async fn create_runtime_writes_a_unique_native_user_message_uuid() {
        let root = TempDir::new().unwrap();
        let profile_dir = root.path().join("claude-profile");
        let cwd = root.path().join("project");
        fs::create_dir_all(&profile_dir).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        let executable = std::env::current_exe().unwrap();
        let cwd_identity = crate::directory_identity(&cwd).unwrap();
        let profile_identity = fake_profile_identity(&profile_dir);
        let target = ClaudeCreateTarget {
            native_id: Uuid::new_v4(),
            origin: "local".into(),
            profile_dir,
            executable_identity: crate::executable_identity(&executable).unwrap(),
            executable,
            cwd,
            cwd_identity,
            profile_identity,
        };
        let mut runtime = ClaudeCliRuntime::launch_new(target).await.unwrap();
        let generation = runtime.owner_generation();
        let mut events = runtime.subscribe();
        wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        let operation = Uuid::new_v4();
        let message = Uuid::new_v4();
        runtime
            .send_text_with_message_uuid(generation, operation, Some(message), "first message")
            .await
            .unwrap();
        wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        let frame: Value = serde_json::from_slice(
            &fs::read(root.path().join("claude-profile/creation-user-frame")).unwrap(),
        )
        .unwrap();
        assert_eq!(frame["type"], "user");
        assert_eq!(frame["uuid"], message.to_string());
        assert_eq!(frame["message"]["content"][0]["text"], "first message");
        runtime.close().await.unwrap();
    }

    async fn wait_for_status(
        receiver: &mut broadcast::Receiver<ClaudeRuntimeEvent>,
        status: ClaudeRuntimeStatus,
    ) -> ClaudeRuntimeEvent {
        timeout(Duration::from_secs(3), async {
            loop {
                match receiver.recv().await {
                    Ok(event) if event.status == status => return event,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => {
                        panic!("runtime event stream closed")
                    }
                }
            }
        })
        .await
        .expect("runtime status timed out")
    }

    async fn wait_for_heartbeat(marker: &Path, previous: Option<&str>) -> String {
        timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(value) = fs::read_to_string(marker)
                    && !value.is_empty()
                    && previous.is_none_or(|previous| value != previous)
                {
                    return value;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("fixture heartbeat timed out")
    }

    async fn assert_heartbeat_stopped(marker: &Path) {
        sleep(Duration::from_millis(100)).await;
        let stopped = fs::read_to_string(marker).unwrap();
        sleep(Duration::from_millis(100)).await;
        assert_eq!(fs::read_to_string(marker).unwrap(), stopped);
    }

    async fn stall_runtime(runtime: &ClaudeCliRuntime) {
        let (started, result) = oneshot::channel();
        runtime
            .commands
            .send(RuntimeCommand::StallForTest { started })
            .await
            .unwrap();
        timeout(Duration::from_secs(3), result)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn handshake_rejects_session_cwd_and_permission_mismatches() {
        for mode in ["old-init", "bad-session", "bad-cwd", "bad-permission"] {
            let root = TempDir::new().unwrap();
            let target = fake_target(&root, mode);
            assert!(
                ClaudeCliRuntime::launch(target).await.is_err(),
                "mode {mode}"
            );
        }
    }

    #[tokio::test]
    async fn model_change_cannot_continue_under_a_different_permission_mode() -> Result<()> {
        let root = TempDir::new()?;
        let mut target = fake_target(&root, "changed-permission");
        target.session.permission_mode = "auto".into();
        let mut runtime = ClaudeCliRuntime::launch(target).await?;
        let owner = runtime.owner_generation();
        let mut events = runtime.subscribe();
        let change = ControlRequest::Set("test-model".into());
        assert!(
            runtime
                .control(owner, Uuid::new_v4(), change)
                .await
                .is_err()
        );
        wait_for_status(&mut events, ClaudeRuntimeStatus::Failed).await;
        assert!(
            runtime
                .send_text(owner, Uuid::new_v4(), "fixture")
                .await
                .is_err()
        );
        let _ = runtime.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn late_results_for_another_session_cannot_make_the_owner_idle() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "changed-session"))
            .await
            .unwrap();
        let mut events = runtime.subscribe();
        runtime
            .send_text(runtime.owner_generation(), Uuid::new_v4(), "fixture")
            .await
            .unwrap();
        wait_for_status(&mut events, ClaudeRuntimeStatus::Failed).await;
        assert!(
            runtime
                .send_text(runtime.owner_generation(), Uuid::new_v4(), "fixture")
                .await
                .is_err()
        );
        let _ = runtime.close().await;
    }

    #[tokio::test]
    async fn send_text_writes_one_plain_text_frame_and_returns_to_idle() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "send"))
            .await
            .unwrap();
        let generation = runtime.owner_generation();
        let mut events = runtime.subscribe();
        let initial = wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        assert_eq!(initial.session_id, runtime.session_id());
        assert_eq!(initial.owner_generation, generation);
        runtime
            .send_text(generation, Uuid::new_v4(), "hello rust")
            .await
            .unwrap();
        wait_for_status(&mut events, ClaudeRuntimeStatus::Running).await;
        wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn native_suggestion_only_follows_the_matching_successful_send() -> Result<()> {
        let root = TempDir::new()?;
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "suggestion")).await?;
        let generation = runtime.owner_generation();
        let mut events = runtime.subscribe();
        let first = Uuid::new_v4();
        assert!(runtime.prompt_suggestion(first).await.is_none());
        runtime.send_text(generation, first, "first").await?;
        wait_for_status(&mut events, ClaudeRuntimeStatus::Running).await;
        wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        let changed = wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        assert!(!serde_json::to_string(&changed)?.contains("private draft"));
        let draft = runtime.prompt_suggestion(first).await.unwrap();
        assert_eq!(draft.text, "private draft");
        assert_eq!(runtime.prompt_suggestion(first).await.unwrap().id, draft.id);
        let second = Uuid::new_v4();
        assert!(runtime.prompt_suggestion(second).await.is_none());
        runtime.send_text(generation, second, "failed").await?;
        wait_for_status(&mut events, ClaudeRuntimeStatus::Running).await;
        wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
        assert!(runtime.prompt_suggestion(first).await.is_none());
        assert!(runtime.prompt_suggestion(second).await.is_none());
        runtime.close().await
    }

    #[tokio::test]
    async fn a_normal_release_preserves_slow_eof_and_rechecks_access_after_reservation()
    -> Result<()> {
        use bridge_domain::cli_release::{Item, Mode, Reservation, Status};
        let root = TempDir::new()?;
        let target = fake_target(&root, "slow-release");
        let store = ClaudeCliStore::new(&target.profile_dir, "local");
        let runtime = ClaudeCliRuntime::launch(target).await?;
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        let mut progress = runtime.subscribe();
        for revoked in [true, false] {
            let active = Arc::new(AtomicBool::new(true));
            let access = active.clone();
            let mut manager = ClaudeConnections::new(
                store.clone(),
                None,
                Uuid::new_v4(),
                gate.clone(),
                move || access.load(Ordering::Acquire),
            );
            manager.add(&runtime);
            let item = Item {
                request: Uuid::new_v4(),
                mode: Mode::Wait,
                target: manager.targets()[0],
                status: Status::Waiting,
                observes: None,
            };
            let (events, mut results) = mpsc::unbounded_channel();
            manager.submit(Reservation::New(vec![item]), move |_, status| {
                if status == Status::Releasing && revoked {
                    active.store(false, Ordering::Release);
                }
                events.send(status)?;
                Ok(true)
            });
            assert_eq!(
                timeout(CLOSE_TIMEOUT, results.recv()).await?,
                Some(Status::Releasing)
            );
            if revoked {
                assert_eq!(
                    timeout(CLOSE_TIMEOUT, results.recv()).await?,
                    Some(Status::Failed)
                );
                assert_eq!(runtime.status(), ClaudeRuntimeStatus::Idle);
            } else {
                wait_for_status(&mut progress, ClaudeRuntimeStatus::Closing).await;
                drop(timeout(Duration::from_secs(1), gate.lock()).await?);
                assert_eq!(
                    timeout(Duration::from_secs(10), results.recv()).await?,
                    Some(Status::Released)
                );
                wait_for_status(&mut progress, ClaudeRuntimeStatus::Exited).await;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn interrupt_sends_native_control_request_and_waits_for_matching_success() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "interrupt"))
            .await
            .unwrap();
        let generation = runtime.owner_generation();
        runtime
            .send_text(generation, Uuid::new_v4(), "interrupt me")
            .await
            .unwrap();
        let interrupt = Uuid::new_v4();
        runtime.interrupt(generation, interrupt).await.unwrap();
        let protocol_request_id =
            fs::read_to_string(root.path().join("claude-profile/interrupt-request-id")).unwrap();
        assert_ne!(protocol_request_id, interrupt.to_string());
        assert!(matches!(
            runtime.status(),
            ClaudeRuntimeStatus::Interrupted | ClaudeRuntimeStatus::Idle
        ));
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn list_models_uses_matching_control_response_and_owner_generation() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "models"))
            .await
            .unwrap();
        let generation = runtime.owner_generation();
        let operation_uuid = Uuid::new_v4();
        let response = runtime
            .list_models(generation, operation_uuid)
            .await
            .unwrap();
        assert_eq!(response["models"].as_array().unwrap().len(), 3);
        let request_id =
            fs::read_to_string(root.path().join("claude-profile/model-request-id")).unwrap();
        assert_ne!(request_id, operation_uuid.to_string());
        assert!(
            runtime
                .list_models(Uuid::new_v4(), Uuid::new_v4())
                .await
                .is_err()
        );
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_model_catalog_drops_only_its_pending_response() {
        let root = TempDir::new().unwrap();
        let runtime = Arc::new(
            ClaudeCliRuntime::launch(fake_target(&root, "models-cancel"))
                .await
                .unwrap(),
        );
        let generation = runtime.owner_generation();
        let pending_runtime = Arc::clone(&runtime);
        let pending = tokio::spawn(async move {
            pending_runtime
                .list_models(generation, Uuid::new_v4())
                .await
        });
        timeout(Duration::from_secs(2), async {
            loop {
                if root.path().join("claude-profile/model-request-id").exists() {
                    break;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        let response = timeout(
            Duration::from_secs(3),
            runtime.list_models(generation, Uuid::new_v4()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(response["models"].as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn pending_tools_follow_cancellation_owner_interrupt_and_single_consumption() -> Result<()>
    {
        for stop in [false, true] {
            let root = TempDir::new()?;
            let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "approval-flow")).await?;
            let generation = runtime.owner_generation();
            let mut events = runtime.subscribe();
            runtime.send_text(generation, Uuid::new_v4(), "ask").await?;
            for _ in 0..4 {
                wait_for_status(&mut events, ClaudeRuntimeStatus::ApprovalRequired).await;
            }
            let pending = runtime.approvals(generation).await?;
            assert_eq!(pending.len(), 2);
            assert_eq!(
                runtime.notification_request_ids(),
                pending.iter().map(|row| row.id).collect::<Vec<_>>()
            );
            assert!(runtime.approvals(Uuid::new_v4()).await.is_err());
            let decide = |index: usize, decision: &str| {
                serde_json::from_value(json!({"requestId":pending[index].id,"decision":decision}))
                    .unwrap()
            };
            if stop {
                runtime.interrupt(generation, Uuid::new_v4()).await?;
                assert_eq!(runtime.status(), ClaudeRuntimeStatus::Interrupted);
                assert!(
                    !runtime
                        .respond(generation, Uuid::new_v4(), decide(0, "accept"))
                        .await?
                );
            } else {
                let op = Uuid::new_v4();
                assert!(
                    !runtime
                        .respond(Uuid::new_v4(), op, decide(0, "accept"))
                        .await?
                );
                assert!(runtime.respond(generation, op, decide(0, "accept")).await?);
                assert_eq!(runtime.notification_request_ids(), vec![pending[1].id]);
                assert_eq!(runtime.status(), ClaudeRuntimeStatus::ApprovalRequired);
                assert!(!runtime.respond(generation, op, decide(1, "accept")).await?);
                assert!(
                    !runtime
                        .respond(generation, Uuid::new_v4(), decide(0, "accept"))
                        .await?
                );
                assert!(
                    runtime
                        .respond(generation, Uuid::new_v4(), decide(1, "decline"))
                        .await?
                );
                wait_for_status(&mut events, ClaudeRuntimeStatus::Idle).await;
            }
            assert!(runtime.approvals(generation).await?.is_empty());
            assert!(runtime.notification_request_ids().is_empty());
            runtime.close().await?;
            assert!(runtime.notification_request_ids().is_empty());
        }
        Ok(())
    }

    #[tokio::test]
    async fn control_requests_are_approval_required_without_automatic_response() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "approval"))
            .await
            .unwrap();
        let mut events = runtime.subscribe();
        let event = wait_for_status(&mut events, ClaudeRuntimeStatus::ApprovalRequired).await;
        assert_eq!(event.session_id, runtime.session_id());
        assert_eq!(event.owner_generation, runtime.owner_generation());
        sleep(Duration::from_millis(400)).await;
        assert!(
            !root
                .path()
                .join("claude-profile/unexpected-control-response")
                .exists()
        );
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn oversized_jsonl_handshake_is_rejected() {
        let root = TempDir::new().unwrap();
        assert!(
            ClaudeCliRuntime::launch(fake_target(&root, "oversized"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn event_broadcast_is_bounded_and_contains_only_sanitized_fields() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "send"))
            .await
            .unwrap();
        let mut events = runtime.subscribe();
        for index in 0..(EVENT_CAPACITY * 3) {
            let status = if index % 2 == 0 {
                ClaudeRuntimeStatus::Running
            } else {
                ClaudeRuntimeStatus::Idle
            };
            publish_status(
                &runtime.state,
                &runtime.events,
                runtime.session_id,
                runtime.owner_generation,
                status,
            );
        }
        assert!(matches!(
            events.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(_))
        ));
        assert!(events.len() <= EVENT_CAPACITY);
        let event = events.recv().await.unwrap();
        assert_eq!(event.session_id, runtime.session_id());
        assert_eq!(event.owner_generation, runtime.owner_generation());
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn close_is_idempotent_and_preserves_an_unrelated_child() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "drop"))
            .await
            .unwrap();
        let marker = root.path().join("claude-profile/heartbeat");
        wait_for_heartbeat(&marker, None).await;
        let other_root = TempDir::new().unwrap();
        let mut other = ClaudeCliRuntime::launch(fake_target(&other_root, "drop"))
            .await
            .unwrap();
        let other_marker = other_root.path().join("claude-profile/heartbeat");
        let previous = wait_for_heartbeat(&other_marker, None).await;

        runtime.close().await.unwrap();
        assert!(runtime.task.is_none());
        assert!(runtime.closed);
        runtime.close().await.unwrap();
        assert_heartbeat_stopped(&marker).await;
        wait_for_heartbeat(&other_marker, Some(&previous)).await;
        other.close().await.unwrap();
    }

    #[tokio::test]
    async fn close_timeout_aborts_and_joins_the_child_owner_task() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "drop"))
            .await
            .unwrap();
        let marker = root.path().join("claude-profile/heartbeat");
        wait_for_heartbeat(&marker, None).await;
        stall_runtime(&runtime).await;

        let started = Instant::now();
        let error = runtime
            .close_with_timeout(Duration::from_millis(25))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cleanup timed out"));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(runtime.task.is_none());
        assert_heartbeat_stopped(&marker).await;
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_close_keeps_the_aborted_task_for_a_second_join() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "drop"))
            .await
            .unwrap();
        let marker = root.path().join("claude-profile/heartbeat");
        wait_for_heartbeat(&marker, None).await;
        stall_runtime(&runtime).await;

        assert!(
            timeout(Duration::from_millis(25), runtime.close())
                .await
                .is_err()
        );
        assert!(runtime.closed);
        assert!(runtime.task.is_some());
        assert_heartbeat_stopped(&marker).await;
        runtime.close().await.unwrap();
        assert!(runtime.task.is_none());
    }

    #[tokio::test]
    async fn failed_close_acknowledgement_still_joins_the_aborted_task() {
        let root = TempDir::new().unwrap();
        let mut runtime = ClaudeCliRuntime::launch(fake_target(&root, "drop"))
            .await
            .unwrap();
        let marker = root.path().join("claude-profile/heartbeat");
        wait_for_heartbeat(&marker, None).await;
        runtime.task.as_ref().unwrap().abort();
        timeout(Duration::from_secs(3), async {
            while !runtime.task.as_ref().unwrap().is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();

        let error = runtime.close().await.unwrap_err();
        assert!(error.to_string().contains("acknowledgement failed"));
        assert!(runtime.task.is_none());
        assert_heartbeat_stopped(&marker).await;
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn dropping_runtime_kills_only_its_owned_child() {
        let root = TempDir::new().unwrap();
        let runtime = ClaudeCliRuntime::launch(fake_target(&root, "drop"))
            .await
            .unwrap();
        let marker = root.path().join("claude-profile/heartbeat");
        timeout(Duration::from_secs(2), async {
            loop {
                if marker.exists() {
                    let first = fs::read_to_string(&marker).unwrap();
                    sleep(Duration::from_millis(40)).await;
                    let second = fs::read_to_string(&marker).unwrap();
                    if first != second {
                        break;
                    }
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        drop(runtime);
        sleep(Duration::from_millis(150)).await;
        let stopped = fs::read_to_string(&marker).unwrap();
        sleep(Duration::from_millis(100)).await;
        assert_eq!(fs::read_to_string(&marker).unwrap(), stopped);
    }
}
