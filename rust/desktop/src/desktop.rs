mod antigravity;
mod api_accounts;
mod claude_approvals;
mod claude_creation;
#[cfg(all(windows, target_arch = "x86_64"))]
mod claude_desktop;
mod claude_maintenance;
mod claude_models;
#[cfg(windows)]
mod claude_quit;
mod claude_remote;
mod client_accounts;
mod cloud;
#[cfg(windows)]
mod codex_hosted;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "desktop/codex_hosted_unix.rs"]
mod codex_hosted;
pub(crate) mod dsh;
mod gateway;
#[cfg(windows)]
pub(crate) mod wsl_import;
mod zcode_relay;

use crate::client_profiles::ClientProfiles;
use crate::lifecycle::CommandLifecycle;
use crate::profile_path::{load_legacy_profile, rust_profile_root};
use crate::remote::RemoteAccess;
use crate::remote::claude::{ClaudeTarget, Transport};
use crate::tray;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use crate::zcode_login_window::{LoginCompletion, ZcodeLoginWindow};
use crate::zcode_mid::{read_saved_link, verify_link, write_saved_link};
use anyhow::{Context, Result, bail, ensure};
use bridge_app::{LiveSession, SkillCatalogReader, submit};
use bridge_codex::accounts::{
    AccountUsageCache, codex_account_model_catalog_projection, valid_read_only_account_id,
};
use bridge_codex::app_server_stdio::StdioRequestError;
use bridge_codex::creation::{
    CliDirectory, CreationSession, EmptyThread, OwnerSession, confirmed_provider,
};
use bridge_codex::{
    ApprovalResponse, ApprovalResponseError, Codex, CodexIdentitySnapshot, CodexProfileSnapshot,
    LiveCodexThread, LocalRuntime, ModelSettingsFailure, PendingCodexThread, ResumeFailure,
    observe_idle_runtime, prepare_async_question_answer, visible_async_question_request,
};
use bridge_domain::{Activity, Delivery, Operation, Source};
use bridge_providers::{
    ClaudeCliRuntime, ClaudeCliStore, ClaudeRuntimeEvent, ClaudeRuntimeStatus, git,
    notifications::{
        self, MAX_RESPONSE_BYTES, build_test_request, save_settings, save_webhook_endpoint,
        settings, validate_delivery_response, visible_webhook, webhook_config,
    },
    workspace,
};
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use bridge_storage::ZcodeLoginWriteGuard;
use bridge_storage::{
    ClaudeOperationReceipt, DesktopTheme, Directory, Journal, LegacyAccountManagement,
    LegacyAccountRow, LegacyCredentialState, Profile, WslTarget, WslTargetRegistry,
    read_legacy_account_credential_states, read_legacy_account_index, read_legacy_wsl_targets,
};
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use bridge_zcode::{OfficialHttp, RelayConnector, VerifiedAgentRelay};
use bridge_zcode::{OfficialJwt, RelayOwnerGuard, RelayTermination};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as StdMutex, RwLock as StdRwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
#[cfg(target_os = "macos")]
use tauri::RunEvent;
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{Mutex, RwLock, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;

struct LegacyWslReview {
    available: bool,
    legacy: Vec<WslTarget>,
    current: Vec<WslTarget>,
}

impl LegacyWslReview {
    fn read(directory: &Directory, source: Option<&Path>) -> Result<Self> {
        Ok(Self {
            available: source.is_some(),
            legacy: source
                .map(read_legacy_wsl_targets)
                .transpose()?
                .unwrap_or_default(),
            current: WslTargetRegistry::open(directory)?.list()?,
        })
    }

    fn imported(&self, target: &WslTarget) -> bool {
        self.current.iter().any(|row| row.id == target.id)
    }

    fn snapshot(&self) -> Value {
        let targets = self
            .legacy
            .iter()
            .map(|target| {
                json!({
                    "id":target.id,
                    "distribution":target.distribution,
                    "user":target.user,
                    "label":target.label,
                    "enabled":target.enabled,
                    "imported":self.imported(target),
                })
            })
            .collect::<Vec<_>>();
        let pending = self
            .legacy
            .iter()
            .filter(|target| !self.imported(target))
            .count();
        json!({"available":self.available, "targets":targets, "pendingCount":pending, "readOnly":true})
    }

    fn prompt(&self) -> String {
        use bridge_transport::safe_confirmation_text;
        let targets = self
            .legacy
            .iter()
            .filter(|target| !self.imported(target))
            .map(|target| {
                format!(
                    "{}  ·  {}@{}  ·  {}",
                    safe_confirmation_text(&target.label),
                    safe_confirmation_text(&target.user),
                    safe_confirmation_text(&target.distribution),
                    if target.enabled { "启用" } else { "停用" }
                )
            })
            .collect::<Vec<_>>();
        format!(
            "将以下 {} 个 WSL Codex 目标导入 Rust 私有登记？\n\n{}\n\n旧登记将保留，导入时无需启动发行版。",
            targets.len(),
            targets.join("\n")
        )
    }
}

struct Console {
    directory: Directory,
    gateway: Arc<Mutex<gateway::State>>,
    updates: crate::updates::Updates,
    default_home: PathBuf,
    legacy_data_dir: Option<PathBuf>,
    history_cursor_key: [u8; 32],
    history_reads: Arc<Semaphore>,
    status_reads: Arc<Semaphore>,
    release_instance: Uuid,
    live_sessions: Arc<RwLock<HashMap<Uuid, Arc<LiveCodexThread>>>>,
    claude_live_sessions: Arc<RwLock<HashMap<String, ClaudeLiveOwner>>>,
    claude_remote: claude_remote::Sessions,
    resume_lock: Arc<Mutex<()>>,
    claude_resume_lock: Arc<Mutex<()>>,
    claude_catalog_read: Mutex<()>,
    #[cfg(windows)]
    claude_quit: claude_quit::Quit,
    #[cfg(windows)]
    codex_initialization: Arc<StdMutex<codex_hosted::Confirmations>>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    claude_desktop: claude_desktop::Panel,
    #[cfg(windows)]
    harness_web: crate::harness::web::Panel,
    dsh: dsh::Panel,
    antigravity_accounts: Arc<Mutex<bridge_providers::antigravity::AccountSources>>,
    write_gate: Arc<Mutex<()>>,
    account_usage_cache: AccountUsageCache,
    api_scan: Arc<Mutex<Option<api_accounts::Scan>>>,
    #[cfg(windows)]
    native_accounts: client_accounts::native::Reviews,
    receipts: Arc<Journal>,
    live_event_app: Arc<StdRwLock<Option<tauri::AppHandle>>>,
    remote: RemoteAccess,
    lifecycle: CommandLifecycle,
    zcode_relay: Arc<Mutex<Option<zcode_relay::Connection>>>,
    zcode_owner_guard: Arc<Mutex<RelayOwnerGuard>>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    zcode_client_id: String,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    zcode_login: ZcodeLoginWindow,
}

#[derive(Clone)]
struct ConsoleShutdown {
    gateway: Arc<Mutex<gateway::State>>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    claude_desktop: claude_desktop::Panel,
    #[cfg(windows)]
    harness_web: crate::harness::web::Panel,
    live_sessions: Arc<RwLock<HashMap<Uuid, Arc<LiveCodexThread>>>>,
    claude_live_sessions: Arc<RwLock<HashMap<String, ClaudeLiveOwner>>>,
    claude_remote: claude_remote::Sessions,
    live_event_app: Arc<StdRwLock<Option<tauri::AppHandle>>>,
    lifecycle: CommandLifecycle,
}

#[derive(Clone)]
struct ClaudeLiveOwner {
    session_uuid: Uuid,
    profile_identity: String,
    session_guard: String,
    runtime: Arc<Mutex<ClaudeCliRuntime>>,
}

fn zcode_connection_response(owner: &bridge_zcode::VerifiedRelayOwner) -> Value {
    json!({
        "ready": true,
        "sid": owner.sid(),
        "mid": owner.mid(),
        "owner": {
            "verified": true,
            "terminalSid": "[redacted]",
            "windowControlSessionId": "[redacted]",
            "connectionId": "[redacted]"
        },
        "readOnly": true
    })
}

fn zcode_remote_history_options(value: Value) -> Result<bridge_zcode::RemoteHistoryOptions> {
    let options: bridge_zcode::RemoteHistoryOptions = serde_json::from_value(value)
        .map_err(|_| anyhow::anyhow!("ZCode 远控历史请求缺少连接代次或包含不支持的字段"))?;
    options.validate()?;
    Ok(options)
}

const LOGIN_STARTUP_ARGUMENT: &str = "--login-startup";

#[cfg(any(test, all(windows, feature = "installed-windows-package")))]
fn package_supports_login_startup(executable: &Path) -> bool {
    if executable.file_name() != Some(OsStr::new("Codex Mobile Bridge.exe")) {
        return false;
    }
    let Some(directory) = executable.parent() else {
        return false;
    };
    ["LICENSE", "NOTICE", "README.md"].iter().all(|name| {
        std::fs::symlink_metadata(directory.join(name))
            .is_ok_and(|metadata| metadata.file_type().is_file())
    })
}

fn login_startup_argument_present(arguments: &[OsString]) -> bool {
    arguments
        .iter()
        .any(|argument| argument == OsStr::new(LOGIN_STARTUP_ARGUMENT))
}

fn should_show_main_window(arguments: &[OsString], installed_package: bool) -> bool {
    !(installed_package && login_startup_argument_present(arguments))
}

fn take_login_startup_setting(value: &mut Value) -> Result<Option<bool>> {
    let fields = value.as_object_mut().context("保存设置请求无效")?;
    match fields.remove("loginStartup") {
        None => Ok(None),
        Some(Value::Bool(enabled)) => Ok(Some(enabled)),
        Some(_) => bail!("登录启动设置无效"),
    }
}

#[cfg(all(windows, feature = "installed-windows-package"))]
fn login_startup_snapshot() -> Result<Value> {
    let executable = std::env::current_exe()?;
    if !package_supports_login_startup(&executable) {
        return Ok(json!({"supported":false,"enabled":false}));
    }
    Ok(json!({
        "supported":true,
        "enabled":bridge_platform::login_startup_enabled(&executable)?
    }))
}

#[cfg(not(all(windows, feature = "installed-windows-package")))]
fn login_startup_snapshot() -> Result<Value> {
    Ok(json!({"supported":false,"enabled":false}))
}

#[cfg(all(windows, feature = "installed-windows-package"))]
fn apply_login_startup(enabled: bool) -> Result<()> {
    let executable = std::env::current_exe()?;
    ensure!(
        package_supports_login_startup(&executable),
        "登录启动仅支持完整安装包"
    );
    ensure!(
        bridge_platform::set_login_startup(&executable, enabled)?,
        "无法核验登录启动设置"
    );
    Ok(())
}

#[cfg(not(all(windows, feature = "installed-windows-package")))]
fn apply_login_startup(_enabled: bool) -> Result<()> {
    bail!("登录启动仅支持完整 Windows 安装包")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionResumeRequest {
    thread: Uuid,
    activate: bool,
}

#[derive(Deserialize)]
struct CodexSessionCreateRequest {
    id: Uuid,
    #[serde(flatten)]
    choice: bridge_codex::catalog::creation::Choice,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionSendRequest {
    thread: Uuid,
    id: Uuid,
    text: String,
    work_mode: Option<bridge_domain::codex_modes::CollaborationMode>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    references: Vec<workspace::ReferenceInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionGoalRequest {
    thread: Uuid,
    id: Uuid,
    change: bridge_domain::codex_modes::GoalChange,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionRenameRequest {
    thread: Uuid,
    id: Uuid,
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionStopRequest {
    thread: Uuid,
    id: Uuid,
    turn: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionContinueRequest {
    thread: Uuid,
    id: Uuid,
    turn_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionCompactRequest {
    thread: Uuid,
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionArchiveRequest {
    thread: Uuid,
    id: Uuid,
    archived: bool,
    #[serde(default)]
    disconnect: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionOrganizationRequest {
    thread: Uuid,
    id: Option<Uuid>,
    kind: Option<String>,
    target_id: Option<String>,
    expected_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionDeleteRequest {
    thread: Uuid,
    id: Uuid,
    scope: Vec<Uuid>,
    confirmed: bool,
    #[serde(default)]
    retry: Option<Vec<Uuid>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionThreadRequest {
    thread: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionRespondRequest {
    thread: Uuid,
    request_id: Value,
    response: CodexApprovalResponseInput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexApprovalDecision {
    decision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexApprovalAnswers {
    answers: std::collections::BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CodexApprovalResponseInput {
    Decision(CodexApprovalDecision),
    Answers(CodexApprovalAnswers),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionAnswerRequest {
    thread: Uuid,
    request_id: String,
    answers: std::collections::BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionSkipQuestionRequest {
    thread: Uuid,
    request_id: String,
    question_id: String,
}

struct DesktopQuestions {
    live: Arc<LiveCodexThread>,
    owner: bridge_domain::CodexOwnerIdentity,
    requests: Vec<Value>,
}

impl DesktopQuestions {
    fn request(&self, id: &str) -> Result<&Value> {
        self.requests
            .iter()
            .find(|request| request["id"] == id)
            .context("此异步问题已处理或已过期")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionModelRequest {
    thread: Uuid,
    model: String,
    effort: Option<String>,
    fast_mode: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexSessionSkillsRequest {
    thread: Uuid,
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: u32,
    #[serde(default = "default_skill_limit")]
    limit: u16,
    #[serde(default)]
    ids: Vec<String>,
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexDiagnosticsRequest {
    thread: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexRevisionsRequest {
    threads: Vec<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaudeRemoteListRequest {
    target: ClaudeTarget,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaudeHistoryRequest {
    id: String,
    before: Option<String>,
    limit: Option<usize>,
    target: Option<ClaudeTarget>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaudeSessionResumeRequest {
    id: String,
    profile_identity: String,
    session_guard: String,
    operation_id: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeSessionCreateRequest {
    operation_id: Uuid,
    cwd: String,
    text: String,
    #[serde(flatten)]
    choice: claude_creation::Choice,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaudeSessionSendRequest {
    id: String,
    owner_generation: Uuid,
    operation_id: Uuid,
    text: String,
    #[serde(default)]
    plugins: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaudeSessionStopRequest {
    id: String,
    owner_generation: Uuid,
    operation_id: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaudeSessionModelsRequest {
    id: String,
    owner_generation: Uuid,
    operation_id: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitStatusRequest {
    thread: Uuid,
    #[serde(default = "default_git_section")]
    section: String,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
    #[serde(default)]
    collapse_untracked: bool,
    #[serde(default)]
    untracked_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitDiffRequest {
    thread: Uuid,
    path: String,
    section: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitHistoryRequest {
    thread: Uuid,
    #[serde(default = "default_git_history_limit")]
    limit: usize,
    #[serde(default = "default_git_reference")]
    reference: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitCommitDetailRequest {
    thread: Uuid,
    revision: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitHistoricalDiffRequest {
    thread: Uuid,
    revision: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitBranchesRequest {
    thread: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceListRequest {
    thread: Uuid,
    #[serde(default)]
    path: String,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    search: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_workspace_sort")]
    sort: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkspacePathRequest {
    thread: Uuid,
    path: String,
}

fn default_workspace_sort() -> String {
    "name-asc".into()
}

fn default_git_section() -> String {
    "all".into()
}

fn default_git_history_limit() -> usize {
    40
}

fn default_git_reference() -> String {
    "all".into()
}

fn default_skill_limit() -> u16 {
    50
}

impl Console {
    fn new(directory: Directory, default_home: PathBuf) -> Result<Self> {
        let directory = directory.into_owned()?;
        let mut history_cursor_key = [0; 32];
        history_cursor_key[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        history_cursor_key[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        let receipts = Arc::new(Journal::open(&directory)?);
        #[cfg(windows)]
        let native_accounts = client_accounts::native::Reviews::open(&directory)?;
        Ok(Self {
            directory,
            gateway: Arc::default(),
            updates: crate::updates::Updates::new()?,
            default_home,
            legacy_data_dir: None,
            history_cursor_key,
            history_reads: Arc::new(Semaphore::new(4)),
            status_reads: Arc::new(Semaphore::new(4)),
            release_instance: Uuid::new_v4(),
            live_sessions: Arc::new(RwLock::new(HashMap::new())),
            claude_live_sessions: Arc::new(RwLock::new(HashMap::new())),
            claude_remote: claude_remote::Sessions::default(),
            resume_lock: Arc::new(Mutex::new(())),
            claude_resume_lock: Arc::new(Mutex::new(())),
            claude_catalog_read: Mutex::new(()),
            #[cfg(windows)]
            claude_quit: claude_quit::Quit::default(),
            #[cfg(windows)]
            codex_initialization: Arc::default(),
            #[cfg(all(windows, target_arch = "x86_64"))]
            claude_desktop: Default::default(),
            #[cfg(windows)]
            harness_web: Default::default(),
            dsh: dsh::Panel::default(),
            antigravity_accounts: Default::default(),
            write_gate: Arc::new(Mutex::new(())),
            account_usage_cache: AccountUsageCache::default(),
            api_scan: Arc::default(),
            #[cfg(windows)]
            native_accounts,
            receipts,
            live_event_app: Arc::new(StdRwLock::new(None)),
            remote: RemoteAccess::unavailable(),
            lifecycle: CommandLifecycle::default(),
            zcode_relay: Arc::new(Mutex::new(None)),
            zcode_owner_guard: Arc::new(Mutex::new(RelayOwnerGuard::default())),
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            zcode_client_id: Uuid::new_v4().to_string(),
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            zcode_login: ZcodeLoginWindow::default(),
        })
    }

    fn shutdown_handle(&self) -> ConsoleShutdown {
        ConsoleShutdown {
            gateway: Arc::clone(&self.gateway),
            #[cfg(all(windows, target_arch = "x86_64"))]
            claude_desktop: self.claude_desktop.clone(),
            #[cfg(windows)]
            harness_web: self.harness_web.clone(),
            live_sessions: Arc::clone(&self.live_sessions),
            claude_live_sessions: Arc::clone(&self.claude_live_sessions),
            claude_remote: self.claude_remote.clone(),
            live_event_app: Arc::clone(&self.live_event_app),
            lifecycle: self.lifecycle.clone(),
        }
    }

    fn set_remote_access(&mut self, remote: RemoteAccess) {
        self.remote = remote;
    }

    fn set_legacy_data_dir(&mut self, path: Option<PathBuf>) {
        self.legacy_data_dir = path;
    }

    fn set_live_event_app(&self, app: tauri::AppHandle) {
        if let Ok(mut slot) = self.live_event_app.write() {
            *slot = Some(app);
        }
    }

    async fn acquire_write_gate(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.write_gate.clone().lock_owned().await
    }

    fn emit_live_event(app: &Arc<StdRwLock<Option<tauri::AppHandle>>>, thread: Uuid) {
        let Ok(slot) = app.read() else {
            return;
        };
        let Some(app) = slot.as_ref() else {
            return;
        };
        let _ = app.emit(
            "bridge:codex-live",
            json!({"thread":thread.to_string(),"kind":"refresh"}),
        );
    }

    async fn snapshot(&self) -> Result<Value> {
        let profile = if self.directory.configured() {
            Some(self.directory.read()?)
        } else {
            None
        };
        let home = profile
            .as_ref()
            .map(|value| &value.codex_home)
            .unwrap_or(&self.default_home);
        let notification_value = notification_snapshot_value(self.directory.root())?;
        let notification_status = notification_value
            .get("notificationStatus")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut value = json!({
            "dataDir":self.directory.root(),"desktopServiceMode":"cli-only","runtime":{"running":false,"available":false},"urls":[],"origins":[],"notificationUrls":[],
            "networkInterfaces":[],"networkStatus":{},"externalStatus":{},"cloudflared":{"available":false,"path":""},
            "credentialsAvailable":false,"devicesAvailable":false,"credentialMigrations":[],"notifications":notification_value,"notificationStatus":notification_status,
            "auth":{"mode":"password","username":profile.as_ref().map_or("admin",|value|value.username.as_str()),
                "sessionHours":profile.as_ref().map_or(12,|value|value.session_hours)},
            "preferences":{"connections":[],"localAccess":false,"lan":false,
                "lanInterfaces":null,"cloudflared":"","tunnel":false,
                "autoStart":false,"codexBin":"",
                "codexHome":home,"port":profile.as_ref().map_or(8787,|value|value.port)},
            "loginStartup":login_startup_snapshot()?,"update":self.updates.snapshot(),"quickTunnel":{}
        });
        gateway::snapshot(self, &mut value).await?;
        Ok(value)
    }

    async fn test_notification(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("通知测试请求无效")?;
        ensure!(
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "channel" | "webhookId")),
            "通知测试请求包含不支持的字段"
        );
        let channel = value
            .get("channel")
            .and_then(Value::as_str)
            .context("通知通道无效")?;
        let config = settings(self.directory.root()).map_err(notification_error)?;
        ensure!(
            channel != "address",
            "Rust 桌面版不运行 Gateway，入口通知由 Linux bridge-cli 提供"
        );
        let request = build_test_request(&config, channel, value.get("webhookId"))
            .map_err(notification_error)?;
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        if request.bypass_system_proxy {
            builder = builder.no_proxy();
        }
        let client = builder.build().context("通知客户端初始化失败")?;
        let mut outbound = client.post(&request.url).body(request.body);
        for (name, value) in request.headers {
            outbound = outbound.header(name, value);
        }
        let failed = |_| anyhow::anyhow!("通知测试失败，请检查服务地址、认证和网络");
        let mut response = outbound.send().await.map_err(failed)?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            ensure!(
                chunk.len() <= MAX_RESPONSE_BYTES - bytes.len(),
                "通知服务响应过大，测试已停止"
            );
            bytes.extend_from_slice(&chunk);
        }
        validate_delivery_response(&request.provider, status, &bytes)
            .map_err(notification_error)?;
        Ok(json!({"ok":true,"message":"测试通知已被服务接受"}))
    }

    async fn account_list_snapshot(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("账号列表请求无效")?;
        ensure!(
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "entry" | "action" | "resetForecast")),
            "账号列表请求包含不支持的字段"
        );
        ensure!(
            valid_account_entry(&value["entry"]) && value["action"] == "list",
            "Rust 预览仅支持本机 Codex 身份只读列表"
        );
        ensure!(
            value
                .get("resetForecast")
                .is_none_or(|refresh| refresh.as_bool() == Some(false)),
            "Rust 预览暂不支持账号额度查询"
        );

        let source = self.codex_read_source(&value).await?;
        let entry = value["entry"].as_str().context("账号入口无效")?;
        let snapshot = self.account_snapshot_at(&source.0, entry).await?;
        ensure!(
            self.codex_read_source(&value).await? == source,
            "读取账号时配置已变化"
        );
        Ok(snapshot)
    }

    async fn account_details(&self, value: Value) -> Result<Value> {
        let (id, section, refresh) = parse_read_only_account_details_request(value.clone())?;
        let source = self.codex_read_source(&value).await?;
        let home = &source.0;
        let entry = value["entry"].as_str().context("账号入口无效")?;
        let snapshot = self.account_snapshot_at(home, entry).await?;
        ensure!(
            self.codex_read_source(&value).await? == source,
            "账号配置已变化，请刷新列表"
        );
        let response = if section == AccountDetailsSection::Models {
            ensure!(
                snapshot["activeId"].as_str() == Some(id.as_str()),
                "账号身份已变化，请刷新列表"
            );
            let catalog = Self::catalog_at(home, api_accounts::runtime_source(entry)).await?;
            let verified = self.account_snapshot_at(home, entry).await?;
            ensure!(
                snapshot["activeId"] == verified["activeId"]
                    && snapshot["current"] == verified["current"],
                "Codex 身份在读取模型目录期间发生变化"
            );
            let updated_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            codex_account_model_catalog_projection(verified, &id, catalog, updated_at)?
        } else {
            let mut details = self
                .account_usage_cache
                .details(
                    home,
                    entry,
                    snapshot,
                    &id,
                    refresh,
                    Self::quota_at(home, api_accounts::runtime_source(entry)),
                )
                .await?;
            let mut verified = self.account_snapshot_at(home, entry).await?;
            ensure!(
                verified["activeId"] == details["activeId"]
                    && verified["current"] == details["current"],
                "Codex 身份在读取额度期间发生变化"
            );
            verified["loginAccount"]["details"]["usage"] =
                details["loginAccount"]["details"]["usage"].take();
            verified
        };
        ensure!(
            self.codex_read_source(&value).await? == source,
            "账号配置已变化，请刷新列表"
        );
        Ok(response)
    }

    async fn codex_catalog(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "模型目录请求不接受客户端参数");
        let home = self.selected_codex_home()?;
        let catalog = Self::catalog_at(&home, Source::Desktop).await?;
        ensure!(
            self.selected_codex_home()? == home,
            "Codex 目录已变化，请刷新模型目录"
        );
        Ok(catalog)
    }

    async fn catalog_at(home: &Path, source: Source) -> Result<Value> {
        let preflight = Self::preflight_at(home.to_owned(), source).await?;
        if preflight["status"] != "ready" {
            return Ok(json!({
                "kind":"models",
                "models":[],
                "modelSource":"codex",
                "currentModel":null,
                "currentEffort":null,
                "modelError":preflight["reason"],
                "status":preflight["status"],
                "ownerVerified":false,
                "fastMode":{"allowed":false}
            }));
        }
        let catalog = Codex::new(home.to_owned())
            .with_account_source(source)
            .account_model_catalog()
            .await?;
        let mut response = serde_json::to_value(catalog)?;
        response["status"] = json!("ready");
        response["ownerVerified"] = json!(true);
        Ok(response)
    }

    async fn codex_preflight(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "Codex 运行时预检不接受客户端参数");
        Self::preflight_at(self.selected_codex_home()?, Source::Desktop).await
    }

    async fn preflight_at(home: PathBuf, source: Source) -> Result<Value> {
        let runtime = match tokio::task::spawn_blocking(move || {
            LocalRuntime::discover_for_source(home, source)
        })
        .await?
        {
            Ok(runtime) => runtime,
            Err(_) => {
                return Ok(json!({
                    "status":"blocked",
                    "ownerVerified":false,
                    "reason":"Codex 原生运行时不可用"
                }));
            }
        };
        if !runtime.is_hosted() && !runtime.daemon_socket_exists() {
            return Ok(json!({
                "status":"blocked",
                "ownerVerified":false,
                "reason":"Codex 原生服务未运行"
            }));
        }
        let connected = match runtime.connect_existing(Duration::from_secs(5)).await {
            Ok(connected) => connected,
            Err(_) => {
                return Ok(json!({
                    "status":"unknown",
                    "ownerVerified":false,
                    "reason":"无法核验 Codex 原生运行时身份"
                }));
            }
        };
        let owner_verified = match connected.owner.as_ref() {
            Some(owner) => runtime.verify_owner(&connected.client, owner).await.is_ok(),
            None => false,
        };
        connected.client.close().await;
        if owner_verified {
            Ok(json!({
                "status":"ready",
                "ownerVerified":true,
                "reason":null
            }))
        } else {
            Ok(json!({
                "status":"unknown",
                "ownerVerified":false,
                "reason":"当前平台无法提供 Codex 原生运行时身份证明"
            }))
        }
    }

    async fn codex_quota(&self, value: Value) -> Result<Value> {
        ensure!(
            value.is_null(),
            "Codex quota request does not accept client parameters"
        );
        let home = self.selected_codex_home()?;
        let quota = Self::quota_at(&home, Source::Desktop).await?;
        ensure!(
            self.selected_codex_home()? == home,
            "Codex 目录已变化，请刷新额度"
        );
        Ok(serde_json::to_value(quota)?)
    }

    async fn quota_at(home: &Path, source: Source) -> Result<bridge_codex::CodexQuotaSnapshot> {
        let preflight = Self::preflight_at(home.to_owned(), source).await?;
        ensure!(
            preflight["status"] == "ready",
            "Codex 原生运行时未通过所有者核验：{}",
            preflight["reason"].as_str().unwrap_or("未知原因")
        );
        Codex::new(home.to_owned())
            .with_account_source(source)
            .quota_snapshot()
            .await
            .map_err(|_| anyhow::anyhow!("无法读取当前 Codex 额度"))
    }

    async fn codex_profile_snapshot(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "Codex profile 诊断不接受客户端参数");
        let preflight = self.codex_preflight(Value::Null).await?;
        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        ensure!(
            preflight["status"] == "ready",
            "Codex 原 App 尚未通过运行时核验"
        );
        let mut snapshot = serde_json::to_value(
            Codex::new(home.clone())
                .with_account_source(Source::Desktop)
                .profile_snapshot()
                .await?,
        )?;
        ensure!(
            self.selected_codex_home()? == home,
            "Codex 目录已变化，请刷新资料诊断"
        );
        snapshot["ownerVerified"] = json!(true);
        Ok(snapshot)
    }

    async fn codex_account_switch_preflight(&self, value: Value) -> Result<Value> {
        let id = parse_codex_account_switch_id(value)?;
        let Some(legacy_data_dir) = self.legacy_data_dir.as_deref() else {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target(None, None),
                codex_account_switch_runtime(false, 0, None),
                "legacy_archive_unavailable",
            ));
        };
        let accounts_dir = legacy_data_dir.join("accounts");
        let rows = match read_legacy_account_index(&accounts_dir) {
            Ok(rows) => rows,
            Err(_) => {
                return Ok(codex_account_switch_preflight_projection(
                    &id,
                    "blocked",
                    false,
                    codex_account_switch_target(None, None),
                    codex_account_switch_runtime(false, 0, None),
                    "legacy_index_unavailable",
                ));
            }
        };
        let mut matching = rows.iter().filter(|row| row.id == id);
        let Some(row) = matching.next() else {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target(None, None),
                codex_account_switch_runtime(false, 0, None),
                "target_not_found",
            ));
        };
        if matching.next().is_some() {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, None),
                codex_account_switch_runtime(false, 0, None),
                "target_ambiguous",
            ));
        }
        if row.access_management == LegacyAccountManagement::External {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, None),
                codex_account_switch_runtime(false, 0, None),
                "target_management_external",
            ));
        }
        if row.access_management == LegacyAccountManagement::Unknown {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "unknown",
                false,
                codex_account_switch_target_for_state(row, None),
                codex_account_switch_runtime(false, 0, None),
                "target_management_unknown",
            ));
        }
        let credential_states = match read_legacy_account_credential_states(&accounts_dir, &rows) {
            Ok(states) => states,
            Err(_) => {
                return Ok(codex_account_switch_preflight_projection(
                    &id,
                    "blocked",
                    false,
                    codex_account_switch_target_for_state(row, Some("unavailable")),
                    codex_account_switch_runtime(false, 0, None),
                    "target_credentials_unavailable",
                ));
            }
        };
        let credential_state = credential_states.get(&id).copied();
        let credential_state_name = match credential_state {
            Some(LegacyCredentialState::Verified) => "verified",
            Some(LegacyCredentialState::Unavailable) | None => "unavailable",
        };
        if row.kind != "chatgpt" {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(false, 0, None),
                "target_kind_unsupported",
            ));
        }
        if credential_state != Some(LegacyCredentialState::Verified) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(false, 0, None),
                "target_credentials_unavailable",
            ));
        }

        let home = if self.directory.configured() {
            match self.directory.read() {
                Ok(profile) => profile.codex_home,
                Err(_) => {
                    return Ok(codex_account_switch_preflight_projection(
                        &id,
                        "unknown",
                        false,
                        codex_account_switch_target_for_state(row, Some(credential_state_name)),
                        codex_account_switch_runtime(false, 0, None),
                        "codex_profile_unavailable",
                    ));
                }
            }
        } else {
            self.default_home.clone()
        };
        let runtime = match Self::local_runtime(home, Source::Desktop).await {
            Ok(runtime) => runtime,
            _ => {
                return Ok(codex_account_switch_preflight_projection(
                    &id,
                    "blocked",
                    false,
                    codex_account_switch_target_for_state(row, Some(credential_state_name)),
                    codex_account_switch_runtime(false, 0, None),
                    "codex_runtime_unavailable",
                ));
            }
        };
        if !runtime.is_hosted() && !runtime.daemon_socket_exists() {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(false, 0, None),
                "codex_runtime_not_running",
            ));
        }

        let (profile_before, identity_before, owner_before) =
            match self.codex_account_switch_profile(&runtime).await {
                Ok(snapshot) => snapshot,
                Err(_) => {
                    return Ok(codex_account_switch_preflight_projection(
                        &id,
                        "unknown",
                        false,
                        codex_account_switch_target_for_state(row, Some(credential_state_name)),
                        codex_account_switch_runtime(false, 0, None),
                        "codex_profile_unavailable",
                    ));
                }
            };
        if let Some(reason) = codex_account_switch_profile_rejection(&profile_before) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    profile_before.owner_verified,
                    0,
                    Some(&profile_before),
                ),
                reason,
            ));
        }
        if let Some(reason) = codex_account_switch_identity_rejection(&identity_before) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    profile_before.owner_verified,
                    0,
                    Some(&profile_before),
                ),
                reason,
            ));
        }

        let idle =
            match observe_idle_runtime(&runtime, Duration::from_secs(5), Duration::from_secs(4))
                .await
            {
                Ok(idle) => idle,
                Err(_) => {
                    return Ok(codex_account_switch_preflight_projection(
                        &id,
                        "unknown",
                        false,
                        codex_account_switch_target_for_state(row, Some(credential_state_name)),
                        codex_account_switch_runtime(
                            profile_before.owner_verified,
                            0,
                            Some(&profile_before),
                        ),
                        "codex_idle_unknown",
                    ));
                }
            };
        let (profile_after, identity_after, owner_after) =
            match self.codex_account_switch_profile(&runtime).await {
                Ok(snapshot) => snapshot,
                Err(_) => {
                    return Ok(codex_account_switch_preflight_projection(
                        &id,
                        "unknown",
                        false,
                        codex_account_switch_target_for_state(row, Some(credential_state_name)),
                        codex_account_switch_runtime(
                            false,
                            idle.loaded_thread_count,
                            Some(&profile_before),
                        ),
                        "codex_profile_unavailable",
                    ));
                }
            };
        let current_home = self
            .selected_codex_home()
            .ok()
            .and_then(|path| path.canonicalize().ok());
        if owner_before != owner_after || current_home.as_deref() != Some(runtime.home()) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "unknown",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    false,
                    idle.loaded_thread_count,
                    Some(&profile_before),
                ),
                "codex_owner_changed",
            ));
        }
        if identity_before != identity_after {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "unknown",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    profile_before.owner_verified,
                    idle.loaded_thread_count,
                    Some(&profile_before),
                ),
                "codex_identity_changed",
            ));
        }
        if profile_before != profile_after {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "unknown",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    false,
                    idle.loaded_thread_count,
                    Some(&profile_before),
                ),
                "codex_profile_changed",
            ));
        }
        if let Some(reason) = codex_account_switch_profile_rejection(&profile_after) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    profile_after.owner_verified,
                    idle.loaded_thread_count,
                    Some(&profile_after),
                ),
                reason,
            ));
        }
        if let Some(reason) = codex_account_switch_identity_rejection(&identity_after) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                "blocked",
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    profile_after.owner_verified,
                    idle.loaded_thread_count,
                    Some(&profile_after),
                ),
                reason,
            ));
        }
        let admission = crate::account_switch_admission::PreflightEvidence {
            account_id: &id,
            target_verified: credential_state == Some(LegacyCredentialState::Verified),
            owner_before: Some(&owner_before),
            owner_after: Some(&owner_after),
            profile_before: &profile_before,
            profile_after: &profile_after,
            identity_before: &identity_before,
            identity_after: &identity_after,
            idle_observation: Some(idle),
        };
        if let Err(rejection) = crate::account_switch_admission::evaluate(&admission) {
            return Ok(codex_account_switch_preflight_projection(
                &id,
                rejection.status(),
                false,
                codex_account_switch_target_for_state(row, Some(credential_state_name)),
                codex_account_switch_runtime(
                    profile_after.owner_verified,
                    idle.loaded_thread_count,
                    Some(&profile_after),
                ),
                rejection.reason_code(),
            ));
        }
        Ok(codex_account_switch_preflight_projection(
            &id,
            "blocked",
            false,
            codex_account_switch_target_for_state(row, Some(credential_state_name)),
            codex_account_switch_runtime(true, idle.loaded_thread_count, Some(&profile_after)),
            "account_switch_not_implemented",
        ))
    }

    async fn codex_account_switch_profile(
        &self,
        runtime: &LocalRuntime,
    ) -> Result<(
        CodexProfileSnapshot,
        CodexIdentitySnapshot,
        bridge_domain::RuntimeOwnerIdentity,
    )> {
        let connection = runtime
            .connect_existing(Duration::from_secs(5))
            .await
            .context("Codex account preflight could not connect to the existing owner")?;
        let Some(owner) = connection.owner.clone() else {
            connection.client.close().await;
            bail!("Codex account preflight requires a verified runtime owner");
        };
        let result = async {
            owner.validate()?;
            runtime
                .verify_owner(&connection.client, &owner)
                .await
                .context("Codex runtime owner could not be verified before profile read")?;
            let profile = bridge_codex::identity::read_profile_with(&connection.client).await?;
            let identity_before = bridge_codex::identity::read_with(&connection.client).await?;
            let identity_after = bridge_codex::identity::read_with(&connection.client).await?;
            ensure!(
                identity_before == identity_after,
                "Codex identity changed during account switch preflight"
            );
            ensure!(
                connection.client.is_connected(),
                "Codex app-server disconnected during profile read"
            );
            runtime
                .verify_owner(&connection.client, &owner)
                .await
                .context("Codex runtime owner changed during profile read")?;
            Ok::<_, anyhow::Error>((profile, identity_after))
        }
        .await;
        connection.client.close().await;
        let (mut profile, identity) = result?;
        profile.owner_verified = true;
        Ok((profile, identity, owner))
    }

    async fn codex_read_source(&self, request: &Value) -> Result<(PathBuf, [u8; 32])> {
        let Some(entry) = request.get("entry").filter(|v| *v != "desktop") else {
            return Ok((self.selected_codex_home()?, self.history_cursor_key));
        };
        ensure!(valid_account_entry(entry), "Codex 实例标识无效");
        let entry = entry.as_str().context("Codex 实例标识无效")?;
        let profiles = self.local_profiles();
        let id = entry.to_owned();
        let row = tokio::task::spawn_blocking(move || profiles.resolve_codex(&id)).await??;
        let mut key = Sha256::new();
        key.update(self.history_cursor_key);
        key.update(row.id);
        key.update(row.object_id);
        Ok((row.home, key.finalize().into()))
    }

    async fn codex_sessions(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("会话列表请求无效")?;
        ensure!(
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "query" | "offset" | "archived" | "entry")),
            "会话列表请求包含不支持的字段"
        );
        let query = value.get("query");
        let query = match query {
            None => String::new(),
            Some(Value::String(query)) => {
                ensure!(query.chars().count() <= 200, "会话查询长度无效");
                query.clone()
            }
            _ => bail!("会话查询无效"),
        };
        let offset = match value.get("offset") {
            None => 0,
            Some(Value::Number(offset)) => {
                let offset = offset.as_u64().context("会话列表偏移无效")?;
                ensure!(offset <= u32::MAX as u64, "会话列表偏移无效");
                offset as u32
            }
            _ => bail!("会话列表偏移无效"),
        };
        let archived = match value.get("archived") {
            None => false,
            Some(Value::Bool(archived)) => *archived,
            _ => bail!("归档筛选无效"),
        };
        let source = self.codex_read_source(&value).await?;
        let page = Codex::new(source.0.clone())
            .sessions_page(query, offset, archived, 20)
            .await?;
        if value.get("entry").is_some() {
            ensure!(
                self.codex_read_source(&value).await? == source,
                "会话列表读取期间配置目录已变化"
            );
        }
        Ok(serde_json::to_value(page)?)
    }

    async fn codex_subagents(&self, value: Value) -> Result<Value> {
        use bridge_app::Library;

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Request {
            thread: Uuid,
            id: Option<Uuid>,
            host_id: Option<String>,
            entry: Option<String>,
        }

        let request: Request = serde_json::from_value(value.clone()).context("子智能体请求无效")?;
        let Request {
            thread,
            id,
            host_id,
            entry,
        } = request;
        ensure!(
            !thread.is_nil() && !id.is_some_and(|id| id.is_nil() || id == thread),
            "子智能体标识无效"
        );
        if let Some(host) = host_id {
            ensure!(entry.is_none(), "远端请求不能选择本机实例");
            let view = if host.starts_with("wsl:") {
                let target = self.registered_wsl_target(host.clone()).await?;
                let view = self.remote.wsl_subagents(&target, thread, id).await?;
                ensure!(
                    target == self.registered_wsl_target(host.clone()).await?,
                    "WSL 目标已变化"
                );
                view
            } else {
                let home = self.selected_codex_home()?;
                let view = self.remote.ssh_subagents(&home, &host, thread, id).await?;
                ensure!(home == self.selected_codex_home()?, "SSH 登记目录已变化");
                view
            };
            let mut result = serde_json::to_value(view)?;
            result["hostId"] = json!(host);
            return Ok(result);
        }
        let _permit = self
            .history_reads
            .clone()
            .try_acquire_owned()
            .context("本机会话读取队列已满")?;
        let source = self.codex_read_source(&value).await?;
        let view = Codex::new(source.0.clone())
            .subagents(thread, id)
            .await
            .context("子智能体记录不可用")?;
        ensure!(
            self.codex_read_source(&value).await? == source,
            "子智能体读取期间配置目录已变化"
        );
        Ok(serde_json::to_value(view)?)
    }

    async fn codex_history(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("会话历史请求无效")?;
        ensure!(
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "thread" | "before" | "limit" | "entry")),
            "会话历史请求包含不支持的字段"
        );
        let thread = value
            .get("thread")
            .and_then(Value::as_str)
            .context("会话标识无效")?;
        let thread = Uuid::parse_str(thread).context("会话标识无效")?;
        ensure!(!thread.is_nil(), "会话标识无效");
        let before = match value.get("before") {
            None | Some(Value::Null) => None,
            Some(Value::String(before)) => {
                ensure!(
                    before.len() <= 1_024 && !before.chars().any(char::is_control),
                    "历史分页游标无效"
                );
                Some(before.clone())
            }
            _ => bail!("历史分页游标无效"),
        };
        let limit = match value.get("limit") {
            None => 20,
            Some(Value::Number(limit)) => {
                let limit = limit.as_u64().context("历史分页数量无效")?;
                ensure!((1..=100).contains(&limit), "历史分页数量无效");
                limit as u16
            }
            _ => bail!("历史分页数量无效"),
        };
        let _permit = self
            .history_reads
            .clone()
            .try_acquire_owned()
            .context("本机会话读取队列已满")?;
        let source = self.codex_read_source(&value).await?;
        let page = Codex::with_history_cursor_key(source.0.clone(), source.1)
            .history_page(thread, before, limit)
            .await?;
        if value.get("entry").is_some() {
            ensure!(
                self.codex_read_source(&value).await? == source,
                "会话历史读取期间配置目录已变化"
            );
        }
        let rows = page
            .rows
            .into_iter()
            .map(|row| {
                let mut projected = json!({
                    "id":row.id,
                    "role":row.role,
                    "text":row.text,
                    "truncated":row.truncated
                });
                if let Some(activity) = row.activity.as_ref() {
                    projected["activity"] = project_history_activity(activity);
                }
                projected
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "session":{"id":thread,"title":page.session.title},
            "rows":rows,
            "before":page.before,
            "hasMore":page.has_more,
            "reset":page.reset
        }))
    }

    async fn codex_session_status(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("会话状态请求无效")?;
        ensure!(
            fields.keys().all(|key| key == "thread"),
            "会话状态请求包含不支持的字段"
        );
        let thread = value
            .get("thread")
            .and_then(Value::as_str)
            .context("会话标识无效")?;
        let thread = Uuid::parse_str(thread).context("会话标识无效")?;
        ensure!(!thread.is_nil(), "会话标识无效");
        let _permit = self
            .status_reads
            .clone()
            .try_acquire_owned()
            .context("本机会话状态读取队列已满")?;
        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        let observation = Codex::new(home).observe(thread).await?;
        let live = self.live_sessions.read().await.get(&thread).cloned();
        let active_turn = if observation.loaded
            && let Some(live) = live
        {
            live.active_turn().await?
        } else {
            None
        };
        project_codex_session_status(thread, serde_json::to_value(observation)?, active_turn)
    }

    async fn codex_diagnostics(&self, value: Value) -> Result<Value> {
        let thread = if value.is_null() {
            None
        } else {
            let input: CodexDiagnosticsRequest =
                serde_json::from_value(value).context("Codex 诊断请求无效")?;
            if let Some(thread) = input.thread {
                ensure!(!thread.is_nil(), "会话标识无效");
                Some(thread)
            } else {
                None
            }
        };
        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        let diagnostics = Codex::new(home).discovery_diagnostics(thread).await?;
        Ok(serde_json::to_value(diagnostics)?)
    }

    async fn codex_revisions(&self, value: Value) -> Result<Value> {
        let input: CodexRevisionsRequest =
            serde_json::from_value(value).context("Codex 修订请求无效")?;
        ensure!(input.threads.len() <= 100, "Codex 修订会话数量无效");
        ensure!(
            input.threads.iter().all(|thread| !thread.is_nil()),
            "会话标识无效"
        );
        let threads = input.threads;
        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        let stamps = Codex::new(home).revisions(threads.clone()).await?;
        let mut stamps = stamps.into_iter();
        let database = stamps.next().flatten();
        let sessions = threads
            .into_iter()
            .zip(stamps)
            .map(|(thread, revision)| json!({"thread":thread,"revision":revision}))
            .collect::<Vec<_>>();
        Ok(json!({"database":database,"sessions":sessions}))
    }

    async fn codex_remote_hosts(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "受管 SSH 主机读取不接受客户端参数");
        let home = self.selected_codex_home()?;
        let hosts = Codex::new(home).remote_hosts().await?;
        ensure!(hosts.len() <= 64, "受管 SSH 主机数量超过安全上限");
        let hosts = hosts
            .into_iter()
            .map(|host| {
                json!({
                    "hostId": host.host_id,
                    "alias": host.alias,
                    "displayName": host.display_name,
                })
            })
            .collect::<Vec<_>>();
        let helper = self.remote.helper_summary();
        let helper_available = helper["available"].as_bool().unwrap_or(false);
        Ok(json!({
            "hosts":hosts,
            "readOnly":true,
            "capabilities":{
                "sendText":helper_available,
                "stop":helper_available,
                "approvals":false,
            },
            "helper":helper,
        }))
    }

    fn selected_codex_home(&self) -> Result<PathBuf> {
        if self.directory.configured() {
            Ok(self.directory.read()?.codex_home)
        } else {
            Ok(self.default_home.clone())
        }
    }

    fn codex_connections(&self) -> Result<bridge_codex::live::release::Connections> {
        let home = self.selected_codex_home()?;
        let directory = self.directory.clone();
        let selected = home.clone();
        let default_home = self.default_home.clone();
        let app = self.live_event_app.clone();
        let lifecycle = self.lifecycle.clone();
        #[cfg(windows)]
        let accounts = self.native_accounts.clone();
        Ok(bridge_codex::live::release::Connections {
            home,
            login: None,
            instance: self.release_instance,
            sessions: self.live_sessions.clone(),
            ledger: self.receipts.clone(),
            gate: self.write_gate.clone(),
            authorized: Box::new(move || {
                if lifecycle.is_closing() {
                    return false;
                }
                #[cfg(windows)]
                if accounts.check_codex_selection().is_err() {
                    return false;
                }
                if directory.configured() {
                    directory.read().is_ok_and(|profile| {
                        profile.codex_home == selected && profile.codex_enabled
                    })
                } else {
                    default_home == selected
                }
            }),
            invalidate: Box::new(move |thread| Self::emit_live_event(&app, thread)),
        })
    }

    async fn claude_connections(
        &self,
        request: Option<bridge_providers::ClaudeReleaseRequest>,
    ) -> Result<Value> {
        use bridge_app::cli_release::ReleaseLedger;

        let lifecycle = self.lifecycle.clone();
        #[cfg(windows)]
        let accounts = self.native_accounts.clone();
        let mut manager = bridge_providers::ClaudeConnections::new(
            ClaudeCliStore::from_environment(),
            None,
            self.release_instance,
            self.write_gate.clone(),
            move || {
                #[cfg(windows)]
                if !matches!(accounts.pending(), Ok(None)) {
                    return false;
                }
                !lifecycle.is_closing()
            },
        );
        let owners: Vec<_> = self
            .claude_live_sessions
            .read()
            .await
            .values()
            .cloned()
            .collect();
        for owner in owners {
            let runtime = owner.runtime.lock().await;
            manager.add(&runtime);
        }
        let ledger = self.receipts.clone();
        tokio::task::spawn_blocking(move || {
            let scope = manager.scope()?;
            let Some(request) = request else {
                return manager.snapshot(&ledger.history(scope)?);
            };
            let batch = ledger.reserve_release(scope, &request.0, &manager.targets())?;
            Ok(manager.submit(batch, move |item, status| {
                ledger.transition(scope, item, status)
            }))
        })
        .await?
    }

    async fn codex_remote_sessions(&self, value: Value) -> Result<Value> {
        self.remote
            .list_sessions(self.selected_codex_home()?, value)
            .await
    }

    async fn codex_remote_history(&self, value: Value) -> Result<Value> {
        self.remote
            .history_page(self.selected_codex_home()?, value)
            .await
    }

    async fn codex_remote_model_catalog(&self, value: Value) -> Result<Value> {
        self.remote
            .model_catalog(self.selected_codex_home()?, value)
            .await
    }

    async fn codex_remote_observe(&self, value: Value) -> Result<Value> {
        self.remote
            .observe(self.selected_codex_home()?, value)
            .await
    }

    async fn codex_remote_stop(&self, value: Value) -> Result<Value> {
        let _write = self.acquire_write_gate().await;
        self.remote
            .ssh_stop(self.selected_codex_home()?, value)
            .await
    }

    async fn codex_remote_send(&self, value: Value) -> Result<Value> {
        let _write = self.acquire_write_gate().await;
        self.remote
            .ssh_send_text(self.selected_codex_home()?, value)
            .await
    }

    async fn codex_remote_creation(&self, value: Value, wsl: bool) -> Result<Value> {
        use crate::remote::{CreationRequest, CreationTarget};
        let input: CreationRequest =
            serde_json::from_value(value).context("远端新建会话参数无效")?;
        input.query.validate()?;
        let _write = if matches!(input.query, bridge_transport::CreationQuery::Create { .. }) {
            Some(self.acquire_write_gate().await)
        } else {
            None
        };
        let target = if wsl {
            CreationTarget::Wsl(self.registered_wsl_target(input.host_id.clone()).await?)
        } else {
            CreationTarget::Ssh(self.selected_codex_home()?)
        };
        self.remote.creation(target, input).await
    }

    async fn codex_remote_install_helper(
        &self,
        app: &tauri::AppHandle,
        value: Value,
    ) -> Result<Value> {
        let pending = self
            .remote
            .prepare_install(self.selected_codex_home()?, value)
            .await?;
        if !crate::confirmation::ask(
            app,
            "确认部署 SSH 助手",
            pending.prompt(),
            "部署助手",
            "取消",
        )
        .await?
        {
            return Ok(json!({"status":"cancelled"}));
        }
        let _write = self.acquire_write_gate().await;
        self.remote
            .install_helper(self.selected_codex_home()?, pending)
            .await
    }

    async fn codex_wsl_sessions(&self, value: Value) -> Result<Value> {
        let target = self.resolve_wsl_target(&value).await?;
        self.remote.wsl_sessions(target, value).await
    }

    async fn codex_wsl_history(&self, value: Value) -> Result<Value> {
        let target = self.resolve_wsl_target(&value).await?;
        self.remote.wsl_history_page(target, value).await
    }

    async fn codex_wsl_observe(&self, value: Value) -> Result<Value> {
        let target = self.resolve_wsl_target(&value).await?;
        let status = self.remote.wsl_observe(target.clone(), value).await?;
        ensure!(
            self.registered_wsl_target(target.id.clone()).await? == target,
            "WSL 目标登记已变化"
        );
        Ok(status)
    }

    async fn codex_wsl_stop(&self, value: Value) -> Result<Value> {
        let _write = self.acquire_write_gate().await;
        let target = self.resolve_wsl_target(&value).await?;
        self.remote.wsl_stop(target, value).await
    }

    async fn codex_wsl_send(&self, value: Value) -> Result<Value> {
        let _write = self.acquire_write_gate().await;
        let target = self.resolve_wsl_target(&value).await?;
        self.remote.wsl_send_text(target, value).await
    }

    async fn resolve_wsl_target(&self, value: &Value) -> Result<WslTarget> {
        let host_id = value
            .as_object()
            .context("WSL Codex 请求无效")?
            .get("hostId")
            .and_then(Value::as_str)
            .context("WSL HostId 无效")?
            .to_owned();
        self.registered_wsl_target(host_id).await
    }

    async fn registered_wsl_target(&self, host_id: String) -> Result<WslTarget> {
        ensure!(cfg!(windows), "WSL Codex 读取仅支持 Windows x64");
        let directory = self.directory.clone();
        tokio::task::spawn_blocking(move || {
            WslTargetRegistry::open(&directory)?
                .get(&host_id)?
                .context("WSL 目标未登记或已禁用")
        })
        .await
        .context("WSL 目标读取任务失败")?
    }

    async fn wsl_targets(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "WSL 目标读取不接受客户端参数");
        let directory = self.directory.clone();
        tokio::task::spawn_blocking(move || -> Result<Value> {
            let targets = WslTargetRegistry::open(&directory)?.list()?;
            let targets = targets
                .into_iter()
                .filter(|target| target.enabled)
                .map(|target| {
                    json!({
                        "id": target.id,
                        "distribution": target.distribution,
                        "user": target.user,
                        "label": target.label,
                        "enabled": true,
                    })
                })
                .collect::<Vec<_>>();
            ensure!(targets.len() <= 32, "WSL 目标数量超过安全上限");
            Ok(json!({"targets":targets,"readOnly":true}))
        })
        .await
        .context("WSL 目标读取任务失败")?
    }

    async fn wsl_running_distributions(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "WSL 运行状态读取不接受客户端参数");
        #[cfg(windows)]
        {
            let result = bridge_platform::running_distributions().await;
            Ok(wsl_running_snapshot(result))
        }
        #[cfg(not(windows))]
        {
            Ok(wsl_running_snapshot(Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "WSL 仅支持 Windows",
            ))))
        }
    }

    async fn review_wsl_targets(&self, value: Value) -> Result<LegacyWslReview> {
        ensure!(value.is_null(), "旧 WSL 目标预览不接受客户端参数");
        ensure!(cfg!(windows), "旧 WSL 目标导入仅支持 Windows");
        let source = self
            .legacy_data_dir
            .as_ref()
            .map(|dir| dir.join("codex-entries"));
        let directory = self.directory.clone();
        tokio::task::spawn_blocking(move || LegacyWslReview::read(&directory, source.as_deref()))
            .await
            .context("旧 WSL 目标预览任务失败")?
    }

    async fn wsl_import_legacy_targets(&self, review: LegacyWslReview) -> Result<Value> {
        let source = self
            .legacy_data_dir
            .as_ref()
            .context("没有可读取的旧 WSL 目标登记")?
            .join("codex-entries");
        let _write = self.acquire_write_gate().await;
        let directory = self.directory.clone();
        tokio::task::spawn_blocking(move || {
            let _lock = directory.lock()?;
            let registry = WslTargetRegistry::open(&directory)?;
            ensure!(
                read_legacy_wsl_targets(&source)? == review.legacy
                    && registry.list()? == review.current,
                "WSL 目标登记已变化，请重新确认"
            );
            let imported = registry.import_legacy_targets(&review.legacy)?;
            let snapshot = LegacyWslReview {
                current: registry.list()?,
                ..review
            }
            .snapshot();
            Ok(json!({"status":"complete","imported":imported,"snapshot":snapshot}))
        })
        .await
        .context("旧 WSL 目标导入任务失败")?
    }

    async fn local_session_root(&self, thread: Uuid) -> Result<PathBuf> {
        ensure!(!thread.is_nil(), "会话标识无效");
        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        let provenance = Codex::new(home)
            .provenance(thread)
            .await
            .context("Codex 工作区不可用")?;
        ensure!(
            matches!(provenance.source, Source::Cli | Source::Ide),
            "当前仅支持本机 Codex CLI/IDE 项目工作区"
        );
        let root = PathBuf::from(provenance.cwd.as_str());
        ensure!(root.is_dir(), "Codex 工作区不可用");
        Ok(root)
    }

    async fn local_git_root(&self, thread: Uuid) -> Result<PathBuf> {
        self.local_session_root(thread).await
    }

    async fn git_status(&self, value: Value) -> Result<Value> {
        let input: GitStatusRequest = serde_json::from_value(value).context("Git 状态请求无效")?;
        let root = self.local_git_root(input.thread).await?;
        tokio::task::spawn_blocking(move || {
            git::status(
                &root,
                git::StatusOptions {
                    section: input.section,
                    offset: input.offset,
                    limit: input.limit,
                    collapse_untracked: input.collapse_untracked,
                    untracked_path: input.untracked_path,
                },
            )
        })
        .await
        .context("Git 状态任务失败")?
        .map_err(anyhow::Error::msg)
    }

    async fn git_diff(&self, value: Value) -> Result<Value> {
        let input: GitDiffRequest = serde_json::from_value(value).context("Git 差异请求无效")?;
        let root = self.local_git_root(input.thread).await?;
        tokio::task::spawn_blocking(move || git::diff(&root, &input.path, &input.section))
            .await
            .context("Git 差异任务失败")?
            .map_err(anyhow::Error::msg)
    }

    async fn git_history(&self, value: Value) -> Result<Value> {
        let input: GitHistoryRequest = serde_json::from_value(value).context("Git 历史请求无效")?;
        let root = self.local_git_root(input.thread).await?;
        tokio::task::spawn_blocking(move || git::history(&root, input.limit, &input.reference))
            .await
            .context("Git 历史任务失败")?
            .map_err(anyhow::Error::msg)
    }

    async fn git_commit_detail(&self, value: Value) -> Result<Value> {
        let input: GitCommitDetailRequest =
            serde_json::from_value(value).context("Git 提交详情请求无效")?;
        let root = self.local_git_root(input.thread).await?;
        tokio::task::spawn_blocking(move || git::commit_detail(&root, &input.revision))
            .await
            .context("Git 提交详情任务失败")?
            .map_err(anyhow::Error::msg)
    }

    async fn git_historical_diff(&self, value: Value) -> Result<Value> {
        let input: GitHistoricalDiffRequest =
            serde_json::from_value(value).context("Git 历史差异请求无效")?;
        let root = self.local_git_root(input.thread).await?;
        tokio::task::spawn_blocking(move || {
            git::historical_diff(&root, &input.revision, &input.path)
        })
        .await
        .context("Git 历史差异任务失败")?
        .map_err(anyhow::Error::msg)
    }

    async fn git_branches(&self, value: Value) -> Result<Value> {
        let input: GitBranchesRequest =
            serde_json::from_value(value).context("Git 分支请求无效")?;
        let root = self.local_git_root(input.thread).await?;
        tokio::task::spawn_blocking(move || git::branches(&root))
            .await
            .context("Git 分支任务失败")?
            .map_err(anyhow::Error::msg)
    }

    async fn workspace_list(&self, value: Value) -> Result<Value> {
        let input: WorkspaceListRequest =
            serde_json::from_value(value).context("工作区列表请求无效")?;
        let root = self.local_session_root(input.thread).await?;
        tokio::task::spawn_blocking(move || {
            workspace::list(
                &root,
                &input.path,
                input.hidden,
                &input.search,
                input.offset,
                &input.sort,
            )
        })
        .await
        .context("工作区列表任务失败")?
        .map_err(anyhow::Error::msg)
    }

    async fn workspace_info(&self, value: Value) -> Result<Value> {
        let input: WorkspacePathRequest =
            serde_json::from_value(value).context("工作区文件请求无效")?;
        let root = self.local_session_root(input.thread).await?;
        tokio::task::spawn_blocking(move || workspace::info(&root, &input.path))
            .await
            .context("工作区文件任务失败")?
            .map_err(anyhow::Error::msg)
    }

    async fn workspace_preview(&self, value: Value) -> Result<Value> {
        let input: WorkspacePathRequest =
            serde_json::from_value(value).context("工作区预览请求无效")?;
        let root = self.local_session_root(input.thread).await?;
        tokio::task::spawn_blocking(move || workspace::preview(&root, &input.path))
            .await
            .context("工作区预览任务失败")?
            .map_err(anyhow::Error::msg)
    }

    async fn codex_session_resume(&self, value: Value) -> Result<Value> {
        let input: CodexSessionResumeRequest =
            serde_json::from_value(value).context("会话恢复请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(input.activate, "必须由用户明确确认恢复会话");

        let _write = self.acquire_write_gate().await;
        #[cfg(windows)]
        self.native_accounts.check_codex_selection()?;
        let _resume = self.resume_lock.lock().await;
        // Release the registry read guard before probing or removing a stale connection.
        let existing = self.live_sessions.read().await.get(&input.thread).cloned();
        if let Some(live) = existing {
            if let Ok(owner) = live.owner().await {
                match live.live_status().await {
                    Ok(Some(status)) => {
                        return project_live_session(input.thread, &owner, status, false);
                    }
                    Ok(None) if live.verify_archived().await.is_ok() => {
                        bail!("请先在已归档列表中恢复会话")
                    }
                    _ => {}
                }
            }
            self.live_sessions.write().await.remove(&input.thread);
            live.close().await;
        }

        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        let codex = Codex::new(home.clone());
        let source = codex.provenance(input.thread).await?.source;
        let runtime =
            tokio::task::spawn_blocking(move || LocalRuntime::discover_for_source(home, source))
                .await
                .context("Codex 运行时探测任务失败")??;
        let hosted = runtime.is_hosted();
        let pending = PendingCodexThread::prepare(
            runtime,
            &codex,
            input.thread,
            Duration::from_secs(5),
            Duration::from_secs(10),
        )
        .await
        .context("无法安全核验 Codex 会话身份")?;
        let was_loaded = pending.was_loaded();
        let live = if hosted {
            pending
                .attach_loaded()
                .await
                .context("无法接入原 App 已加载的 Codex 会话")?
        } else {
            let receipts = self.receipts.clone();
            let can_resume =
                tokio::task::spawn_blocking(move || receipts.reserve_resume(input.thread))
                    .await
                    .context("会话恢复回执任务失败")??;
            if !can_resume {
                bail!("上次恢复结果尚未确认；请先检查 Codex 会话，不会自动重复恢复");
            }
            let live = match pending.resume(Duration::from_secs(15)).await {
                Ok(live) => live,
                Err(ResumeFailure::NotSent(error)) => {
                    let receipts = self.receipts.clone();
                    let thread = input.thread;
                    let _ =
                        tokio::task::spawn_blocking(move || receipts.finish_resume(thread, false))
                            .await;
                    bail!("Codex 未恢复会话；未提交任何消息：{error}");
                }
                Err(ResumeFailure::Unknown(error)) => {
                    bail!("Codex 恢复结果尚未确认；不会自动重复恢复：{error}");
                }
            };
            let receipts = self.receipts.clone();
            let thread = input.thread;
            if let Err(error) =
                tokio::task::spawn_blocking(move || receipts.finish_resume(thread, true))
                    .await
                    .context("会话恢复回执任务失败")?
            {
                live.close().await;
                return Err(error);
            }
            live
        };
        let live = Arc::new(live);
        let owner = live.owner().await?;
        let status = live
            .live_status()
            .await?
            .context("Codex 会话已卸载，请重新恢复")?;
        let event_app = self.live_event_app.clone();
        live.start_notification_watch(move |thread| Self::emit_live_event(&event_app, thread))
            .await;
        self.live_sessions.write().await.insert(input.thread, live);
        project_live_session(input.thread, &owner, status, !was_loaded)
    }

    async fn codex_session_detach(&self, value: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Request {
            thread: Uuid,
        }
        let Request { thread } = serde_json::from_value(value).context("会话断开请求无效")?;
        ensure!(!thread.is_nil(), "会话标识无效");
        let _write = self.acquire_write_gate().await;
        let _resume = self.resume_lock.lock().await;
        let live = self.live_sessions.read().await.get(&thread).cloned();
        if let Some(live) = live {
            ensure!(live.is_hosted(), "CLI 连接请使用独立的挂起操作");
            self.live_sessions.write().await.remove(&thread);
            live.close().await;
        }
        Ok(json!({"thread":thread,"detached":true}))
    }

    async fn local_runtime(home: PathBuf, source: Source) -> Result<LocalRuntime> {
        tokio::task::spawn_blocking(move || LocalRuntime::discover_for_source(home, source))
            .await
            .context("Codex 原生运行时发现任务失败")?
    }

    async fn codex_creator(&self, source: Source) -> Result<OwnerSession> {
        #[cfg(windows)]
        self.native_accounts.check_codex_selection()?;
        let runtime = Self::local_runtime(self.selected_codex_home()?, source).await?;
        let connection = match source {
            Source::Desktop => runtime.connect_existing(Duration::from_secs(5)).await,
            Source::Cli => runtime.connect_cli_creator().await,
            _ => bail!("此来源未开放创建"),
        }
        .context("新建会话需要已运行且身份已核验的 Codex owner")?;
        Ok(OwnerSession {
            runtime,
            connection,
        })
    }

    async fn codex_creation_models(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "新建模型目录不接受客户端路径或配置");
        let mut creator = self.codex_creator(Source::Desktop).await?;
        let home = creator.runtime.home().to_owned();
        let result = creator.catalog("tauri|home", Some(&home)).await;
        creator.connection.client.close().await;
        ensure!(
            self.selected_codex_home()?.canonicalize()? == home,
            "Codex 目录已变化"
        );
        Ok(result?.project())
    }

    async fn codex_cli_creation(&self, value: Value) -> Result<Value> {
        use bridge_transport::CreationQuery;
        let query: CreationQuery =
            serde_json::from_value(value).context("本机 CLI 新建会话参数无效")?;
        query.validate()?;
        let _write = if matches!(query, CreationQuery::Create { .. }) {
            Some(self.acquire_write_gate().await)
        } else {
            None
        };
        let home = self.selected_codex_home()?;
        let projects = CliDirectory::discover(
            &Codex::new(home.clone()),
            &home,
            Sha256::digest(b"tauri-cli").into(),
            &self.history_cursor_key,
        )
        .await?;
        let key = match &query {
            CreationQuery::Projects {} => {
                let projects: Vec<_> = projects
                    .into_iter()
                    .map(|row| json!({"key":row.key,"name":row.name}))
                    .collect();
                return Ok(json!({"projects":projects}));
            }
            CreationQuery::Models { project } | CreationQuery::Create { project, .. } => project,
        };
        let project = projects
            .into_iter()
            .find(|row| row.key == *key)
            .context("CLI 项目目录已变化")?;
        let mut creator = self.codex_creator(Source::Cli).await?;
        let result = async {
            ensure!(
                creator.runtime.home() == home.canonicalize()?,
                "Codex 目录已变化"
            );
            project.verify()?;
            match query {
                CreationQuery::Models { .. } => {
                    let catalog = creator
                        .catalog(&project.key, Some(Path::new(&project.cwd)))
                        .await?;
                    project.verify()?;
                    ensure!(
                        self.selected_codex_home()?.canonicalize()? == creator.runtime.home(),
                        "Codex 目录已变化"
                    );
                    Ok(catalog.project())
                }
                CreationQuery::Create {
                    request,
                    title,
                    selection,
                    ..
                } => {
                    let input = CodexSessionCreateRequest {
                        id: request,
                        choice: bridge_codex::catalog::creation::Choice::Selected(selection),
                    };
                    self.create_on_owner(input, &mut creator, Some(&project), title.trim())
                        .await
                }
                CreationQuery::Projects {} => unreachable!(),
            }
        }
        .await;
        creator.connection.client.close().await;
        result
    }

    async fn codex_session_create(&self, value: Value) -> Result<Value> {
        let input: CodexSessionCreateRequest =
            serde_json::from_value(value).context("新建 Codex 会话请求无效")?;
        ensure!(!input.id.is_nil(), "创建请求标识无效");
        let _write = self.acquire_write_gate().await;
        let mut creator = self.codex_creator(Source::Desktop).await?;
        let result = self.create_on_owner(input, &mut creator, None, "").await;
        creator.connection.client.close().await;
        result
    }

    async fn create_on_owner(
        &self,
        input: CodexSessionCreateRequest,
        creator: &mut OwnerSession,
        cli: Option<&CliDirectory>,
        title: &str,
    ) -> Result<Value> {
        let owner = creator
            .connection
            .owner
            .as_ref()
            .context("Codex owner 身份未核验，已拒绝新建会话")?;
        let home = self.selected_codex_home()?;
        let owner_home = creator.runtime.home().to_owned();
        ensure!(home.canonicalize()? == owner_home, "Codex 目录已变化");
        let (source, cwd, scope, binding) = match cli {
            Some(project) => {
                project.verify()?;
                let intent = serde_json::to_vec(&(
                    "tauri-cli-create-v1",
                    input.id,
                    &owner_home,
                    &project.cwd,
                    &project.object_id,
                    title,
                ))?;
                (
                    Source::Cli,
                    Path::new(&project.cwd),
                    project.key.as_str(),
                    Sha256::digest(intent).into(),
                )
            }
            None => (
                Source::Desktop,
                owner_home.as_path(),
                "tauri|home",
                create_intent_fingerprint(input.id, &home)?,
            ),
        };
        let intent = input.choice.bind_intent(binding);
        let runtime = create_runtime_fingerprint(owner)?;
        let reservation = self.receipts.reserve_creation(input.id, intent, runtime)?;
        let (thread_id, started_provider) = match reservation {
            bridge_storage::CreationReservation::Unknown => {
                bail!("上次新建结果尚未确认，请刷新会话列表，不会自动重试")
            }
            bridge_storage::CreationReservation::Created {
                thread_id,
                complete: true,
            } => {
                return Ok(json!({"thread":thread_id,"status":"created","replayed":true}));
            }
            bridge_storage::CreationReservation::Created {
                thread_id,
                complete: false,
            } => (thread_id, None),
            bridge_storage::CreationReservation::Reserved => {
                let mut params = json!({"cwd":cwd,"ephemeral":false,"historyMode":"paginated"});
                if cli.is_some() {
                    params["threadSource"] = json!("cli");
                }
                let prepared = async {
                    let mut provider = None;
                    if let Some(selection) = input.choice.selection() {
                        let current = creator.catalog(scope, Some(cwd)).await?;
                        current.apply(selection, &mut params)?;
                        provider = Some(current.provider);
                    }
                    ensure!(
                        self.selected_codex_home()?.canonicalize()? == owner_home,
                        "Codex 目录已变化"
                    );
                    if let Some(project) = cli {
                        project.verify()?;
                    }
                    Ok::<_, anyhow::Error>(provider)
                }
                .await;
                let not_sent = |reason: anyhow::Error| -> Result<Value> {
                    self.receipts
                        .release_pending(
                            input.id,
                            intent,
                            runtime,
                            &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(
                                "thread/start not dispatched"
                            )),
                        )
                        .context("新建请求未派发，回执释放失败")?;
                    Err(reason)
                };
                let selected = match prepared {
                    Ok(provider) => provider,
                    Err(error) => return not_sent(error),
                };
                let response = match creator.request("thread/start", params).await {
                    Ok(response) => response,
                    Err(StdioRequestError::NotSent(_)) => {
                        return not_sent(anyhow::anyhow!("Codex 未接收新建请求"));
                    }
                    Err(StdioRequestError::Unknown(_)) => bail!("新建结果尚未确认，不会自动重试"),
                };
                if let (Some(selection), Some(provider)) = (input.choice.selection(), selected) {
                    bridge_codex::catalog::creation::verify_start(
                        selection, &response, &provider, cwd,
                    )?;
                }
                let provider = confirmed_provider(&response, cwd)?.to_owned();
                ensure!(
                    response["thread"]["projectId"].is_null(),
                    "原生项目归属已变化"
                );
                let id = response["thread"]["id"]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .filter(|id| !id.is_nil())
                    .context("thread/start 返回的会话标识无效")?;
                self.receipts
                    .record_created(input.id, intent, runtime, id)?;
                (id, Some(provider))
            }
        };
        ensure!(
            self.selected_codex_home()?.canonicalize()? == owner_home,
            "Codex 目录已变化"
        );
        if let Some(project) = cli {
            project.verify()?;
        }
        let thread = EmptyThread {
            id: thread_id,
            cwd,
            title,
            project: None,
            directory_identity: cli.map(|project| project.object_id.as_str()),
        };
        let replayed = started_provider.is_none();
        let provider = thread.finish(creator, !replayed).await?;
        ensure!(
            started_provider.is_none_or(|expected| expected == provider),
            "Codex 创建前后接入不一致"
        );
        thread.verify_index(&owner_home, source, &provider).await?;
        self.receipts
            .mark_complete(input.id, intent, runtime, thread_id)?;
        Ok(
            json!({"thread":thread_id,"status":"created","replayed":replayed,"provider":provider,"cwd":cwd}),
        )
    }

    async fn codex_session_send(&self, value: Value) -> Result<Value> {
        let input: CodexSessionSendRequest =
            serde_json::from_value(value).context("会话发送请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.id.is_nil(), "请求标识无效");
        ensure!(
            !input.text.trim().is_empty() && input.text.chars().count() <= 100_000,
            "消息内容无效"
        );
        ensure!(input.skills.len() <= 8, "最多选择 8 个 Skill");
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话所有者与请求不匹配"
        );
        let references = resolve_project_references(&owner, input.references).await?;
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Send {
                text: input.text,
                work_mode: input.work_mode,
                skills: input.skills,
                references,
                attachments: Vec::new(),
            },
        )
        .await?;
        Ok(json!({
            "thread":input.thread,
            "requestId":input.id,
            "status":delivery
        }))
    }

    async fn codex_session_continue(&self, value: Value) -> Result<Value> {
        let input: CodexSessionContinueRequest =
            serde_json::from_value(value).context("继续任务请求无效")?;
        ensure!(
            !input.thread.is_nil() && !input.id.is_nil(),
            "会话或请求标识无效"
        );
        let _write = self.acquire_write_gate().await;
        #[cfg(windows)]
        self.native_accounts.check_codex_selection()?;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(owner.thread.thread_id == input.thread, "会话归属已变化");
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::ContinueTask {
                turn: input.turn_id,
            },
        )
        .await?;
        Ok(json!({"thread":input.thread,"requestId":input.id,"status":delivery}))
    }

    async fn codex_session_modes(&self, value: Value) -> Result<Value> {
        let input: CodexSessionThreadRequest =
            serde_json::from_value(value).context("会话模式请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        let live = self.live_session(input.thread).await?;
        ensure!(live.thread_id() == input.thread, "会话归属已变化");
        let mut modes = serde_json::to_value(live.work_modes().await?)?;
        if modes["goal"].is_null()
            && let Ok(Some(turn)) = live.continuation_target().await
            && self.receipts.can_continue_task(input.thread, &turn)?
        {
            modes["resumeTurnId"] = json!(turn);
            modes["capabilities"]["resumeTask"] = json!(true);
        }
        Ok(modes)
    }

    async fn codex_session_goal(&self, value: Value) -> Result<Value> {
        let input: CodexSessionGoalRequest =
            serde_json::from_value(value).context("目标操作请求无效")?;
        ensure!(
            !input.thread.is_nil() && !input.id.is_nil(),
            "会话或请求标识无效"
        );
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(owner.thread.thread_id == input.thread, "会话归属已变化");
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Goal {
                change: input.change,
            },
        )
        .await?;
        Ok(json!({"thread":input.thread,"requestId":input.id,"status":delivery}))
    }

    async fn codex_session_rename(&self, value: Value) -> Result<Value> {
        let input: CodexSessionRenameRequest =
            serde_json::from_value(value).context("会话重命名请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.id.is_nil(), "请求标识无效");
        let title = input.title.trim().to_owned();
        ensure!(
            !title.is_empty()
                && title.chars().count() <= 120
                && !title.chars().any(char::is_control),
            "会话名称必须为 1 至 120 个字符且不能包含控制字符"
        );
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话所有者与请求不匹配"
        );
        ensure!(
            live.status().await?.as_deref() == Some("idle"),
            "Codex 任务仍在运行；请先停止后再删除"
        );
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Rename {
                title: title.clone(),
            },
        )
        .await?;
        Ok(json!({
            "thread":input.thread,
            "requestId":input.id,
            "status":delivery,
            "title":title
        }))
    }

    async fn codex_session_compact(&self, value: Value) -> Result<Value> {
        let input: CodexSessionCompactRequest =
            serde_json::from_value(value).context("上下文压缩请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.id.is_nil(), "请求标识无效");
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话所有者与请求不匹配"
        );
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Compact,
        )
        .await?;
        Ok(json!({
            "thread":input.thread,
            "requestId":input.id,
            "status":delivery
        }))
    }

    async fn codex_session_archive(&self, value: Value) -> Result<Value> {
        let input: CodexSessionArchiveRequest =
            serde_json::from_value(value).context("聊天归档请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.id.is_nil(), "请求标识无效");
        ensure!(!input.disconnect || input.archived, "聊天归档设置无效");
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话所有者与请求不匹配"
        );
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Archive {
                archived: input.archived,
                disconnect: input.disconnect,
            },
        )
        .await?;
        ensure!(
            delivery != Delivery::Rejected,
            "Codex 未接收归档设置；未修改聊天"
        );
        Ok(json!({
            "thread":input.thread,
            "requestId":input.id,
            "status":if delivery == Delivery::Accepted {"confirmed"} else {"unknown"},
            "archived":input.archived
        }))
    }

    async fn codex_session_organization(&self, value: Value) -> Result<Value> {
        let input: CodexSessionOrganizationRequest =
            serde_json::from_value(value).context("会话分类请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话所有者与请求不匹配"
        );
        let Some(request_id) = input.id else {
            ensure!(
                input.kind.is_none() && input.target_id.is_none() && input.expected_id.is_none(),
                "会话分类请求无效"
            );
            return live.organization_snapshot().await;
        };
        let category = input.kind.context("会话分类类型无效")?;
        ensure!(
            matches!(category.as_str(), "project" | "section"),
            "会话分类类型无效"
        );
        ensure!(!request_id.is_nil(), "请求标识无效");
        let _write = self.acquire_write_gate().await;
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            request_id,
            Operation::Organization {
                category,
                target_id: input.target_id,
                expected_id: input.expected_id,
            },
        )
        .await?;
        let mut snapshot = live.organization_snapshot().await?;
        snapshot["requestId"] = json!(request_id);
        snapshot["status"] = json!(if delivery == Delivery::Accepted {
            "confirmed"
        } else {
            "unknown"
        });
        Ok(snapshot)
    }

    async fn codex_session_delete(&self, value: Value) -> Result<Value> {
        let input: CodexSessionDeleteRequest =
            serde_json::from_value(value).context("会话删除请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.id.is_nil(), "请求标识无效");
        ensure!(
            input.confirmed && input.scope == vec![input.thread],
            "请重新确认删除范围"
        );
        ensure!(
            input.retry.as_ref().is_none_or(|retry| {
                !retry.is_empty() && retry.len() <= 16 && retry.iter().all(|id| !id.is_nil())
            }),
            "请重新核对待确认的删除记录"
        );
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话所有者与请求不匹配"
        );
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Delete {
                scope: input.scope.clone(),
            },
        )
        .await?;
        if delivery == Delivery::Accepted {
            let mut sessions = self.live_sessions.write().await;
            if sessions
                .get(&input.thread)
                .is_some_and(|current| Arc::ptr_eq(current, &live))
            {
                sessions.remove(&input.thread);
            }
            drop(sessions);
            live.close().await;
        }
        Ok(json!({
            "thread":input.thread,
            "requestId":input.id,
            "status":if delivery == Delivery::Accepted {"confirmed"} else {"unknown"},
            "scope":input.scope
        }))
    }

    async fn codex_session_stop(&self, value: Value) -> Result<Value> {
        let input: CodexSessionStopRequest =
            serde_json::from_value(value).context("会话停止请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.id.is_nil(), "请求标识无效");
        ensure!(
            bridge_domain::valid_codex_turn_id(&input.turn),
            "任务标识无效"
        );
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        let delivery = submit(
            live.as_ref(),
            self.receipts.as_ref(),
            &owner,
            input.id,
            Operation::Stop { turn: input.turn },
        )
        .await?;
        Ok(json!({
            "thread":input.thread,
            "requestId":input.id,
            "status":delivery
        }))
    }

    async fn codex_session_approvals(&self, value: Value) -> Result<Value> {
        let input: CodexSessionThreadRequest =
            serde_json::from_value(value).context("审批列表请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话归属已变化"
        );
        Ok(json!({
            "thread":input.thread,
            "ownerVerified":true,
            "approvals":live.pending_approvals()
        }))
    }

    async fn codex_session_respond(&self, value: Value) -> Result<Value> {
        let input: CodexSessionRespondRequest =
            serde_json::from_value(value).context("审批回应请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话归属已变化"
        );
        let response = match input.response {
            CodexApprovalResponseInput::Decision(decision) => {
                ApprovalResponse::Decision(decision.decision)
            }
            CodexApprovalResponseInput::Answers(answers) => {
                ApprovalResponse::Answers(answers.answers)
            }
        };
        live.respond_to_approval(&input.request_id, response)
            .await
            .map_err(approval_response_failure)?;
        Ok(json!({
            "thread":input.thread,
            "submitted":true,
            "ownerVerified":true
        }))
    }

    async fn desktop_questions(&self, thread: Uuid) -> Result<DesktopQuestions> {
        ensure!(!thread.is_nil(), "会话标识无效");
        let live = self.live_session(thread).await?;
        let owner = live.owner().await?;
        ensure!(
            cfg!(all(windows, target_arch = "x86_64")),
            "异步问题仅支持 Windows x64 本机 Codex CLI/IDE"
        );
        ensure!(
            owner.thread.thread_id == thread
                && matches!(owner.thread.source, Source::Cli | Source::Ide),
            "异步问题只支持本机 Codex CLI/IDE"
        );
        let mut requests = Vec::new();
        for request in live.pending_async_questions().await? {
            let id = request["id"].as_str().context("异步问题请求标识无效")?;
            let skipped = self.receipts.async_question_skips(&owner, id)?;
            if let Some(visible) = visible_async_question_request(request, &skipped) {
                requests.push(visible);
            }
        }
        ensure!(
            live.owner().await? == owner && Arc::ptr_eq(&live, &self.live_session(thread).await?),
            "异步问题连接已变化"
        );
        Ok(DesktopQuestions {
            live,
            owner,
            requests,
        })
    }

    async fn codex_session_questions(&self, value: Value) -> Result<Value> {
        let input: CodexSessionThreadRequest =
            serde_json::from_value(value).context("异步问题请求无效")?;
        let pending = self.desktop_questions(input.thread).await?;
        Ok(json!({
            "thread":input.thread,
            "ownerVerified":true,
            "questions":pending.requests
        }))
    }

    async fn codex_session_model_catalog(&self, value: Value) -> Result<Value> {
        let input: CodexSessionThreadRequest =
            serde_json::from_value(value).context("会话模型目录请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话归属已变化"
        );
        let mut catalog = serde_json::to_value(live.model_catalog().await?)?;
        catalog["thread"] = json!(input.thread);
        Ok(catalog)
    }

    async fn codex_session_model(&self, value: Value) -> Result<Value> {
        let input: CodexSessionModelRequest =
            serde_json::from_value(value).context("会话模型设置请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(!input.model.trim().is_empty(), "模型标识无效");
        let _write = self.acquire_write_gate().await;
        let live = self.live_session(input.thread).await?;
        let owner = live.owner().await?;
        ensure!(
            owner.thread.thread_id == input.thread,
            "Codex 会话归属已变化"
        );
        let outcome = live
            .update_model_settings(&owner, input.model, input.effort, input.fast_mode)
            .await
            .map_err(model_settings_failure)?;
        Ok(json!({
            "thread":input.thread,
            "model":outcome.model,
            "effort":outcome.effort,
            "serviceTier":outcome.service_tier,
            "confirmed":outcome.confirmed
        }))
    }

    async fn codex_session_skills(&self, value: Value) -> Result<Value> {
        let input: CodexSessionSkillsRequest =
            serde_json::from_value(value).context("会话 Skill 目录请求无效")?;
        ensure!(!input.thread.is_nil(), "会话标识无效");
        ensure!(
            input.query.chars().count() <= 1_024 && !input.query.chars().any(char::is_control),
            "Skill 搜索条件无效"
        );
        ensure!((1..=500).contains(&input.limit), "Skill 目录分页大小无效");
        ensure!(input.ids.len() <= 8, "最多保留 8 个已选 Skill");
        for id in &input.ids {
            ensure!(
                id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "Skill 标识无效"
            );
        }
        let _root = self.local_session_root(input.thread).await?;
        let home = if self.directory.configured() {
            self.directory.read()?.codex_home
        } else {
            self.default_home.clone()
        };
        let catalog = Codex::new(home)
            .skills(
                input.thread,
                input.query,
                input.offset,
                input.limit,
                input.ids,
                input.refresh,
            )
            .await?;
        Ok(serde_json::to_value(catalog)?)
    }

    async fn remote_claude_history(
        &self,
        target: ClaudeTarget,
        query: bridge_transport::ClaudeRead,
    ) -> Result<Value> {
        let _permit = self.remote.claude_slot(&target, false)?;
        let endpoint = self.claude_endpoint(&target).await?;
        let snapshot = self.remote.claude_read(&endpoint, query).await?;
        self.verify_claude_registration(
            &endpoint.registration,
            snapshot.windows_directory.as_deref(),
        )
        .await?;
        target.response(snapshot.page)
    }

    async fn claude_sessions(&self, value: Value) -> Result<Value> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if value == json!({"desktop":true}) {
            return self
                .claude_desktop
                .read(bridge_providers::claude_desktop::Read::List)
                .await;
        }
        if !value.is_null() {
            let input: ClaudeRemoteListRequest = serde_json::from_value(value)
                .context("Claude 会话列表不接受客户端参数，请选择已登记的远端目标")?;
            return self
                .remote_claude_history(input.target, bridge_transport::ClaudeRead::List {})
                .await;
        }
        let store = ClaudeCliStore::from_environment();
        tokio::task::spawn_blocking(move || -> Result<Value> {
            Ok(serde_json::to_value(store.list()?)?)
        })
        .await
        .context("Claude 会话列表任务失败")?
    }

    async fn claude_session_create(&self, value: Value) -> Result<Value> {
        let input: ClaudeSessionCreateRequest =
            serde_json::from_value(value).context("Claude 新建会话请求无效")?;
        ensure!(!input.operation_id.is_nil(), "Claude 创建请求标识无效");
        claude_creation::validate_cwd(&input.cwd)?;
        bridge_providers::claude_control::validate_text(&input.text)?;
        let _write = self.acquire_write_gate().await;
        let _resume = self.claude_resume_lock.lock().await;
        #[cfg(windows)]
        ensure!(
            self.native_accounts.pending()?.is_none(),
            "请先核对上次接入切换"
        );
        let store = ClaudeCliStore::from_environment();
        let cwd = PathBuf::from(&input.cwd);
        let target = tokio::task::spawn_blocking({
            let store = store.clone();
            let operation_id = input.operation_id;
            move || store.prepare_create_target(operation_id, &cwd)
        })
        .await
        .context("Claude 创建目标核验任务失败")??;
        let intent_fingerprint = input
            .choice
            .bind(claude_create_intent_fingerprint(&target, &input.text)?)?;
        let runtime_fingerprint = claude_create_runtime_fingerprint(&target)?;
        let reservation = tokio::task::spawn_blocking({
            let receipts = self.receipts.clone();
            let operation_id = input.operation_id;
            move || receipts.reserve_creation(operation_id, intent_fingerprint, runtime_fingerprint)
        })
        .await
        .context("Claude 创建回执预约失败")??;
        let session_id = format!("claude:local:{}", input.operation_id);
        match reservation {
            bridge_storage::CreationReservation::Unknown => {
                return Ok(json!({
                    "id":session_id,
                    "sessionUuid":input.operation_id,
                    "operationId":input.operation_id,
                    "status":"unknown",
                    "replayed":true
                }));
            }
            bridge_storage::CreationReservation::Created {
                thread_id,
                complete,
            } => {
                ensure!(
                    thread_id == input.operation_id,
                    "Claude 创建回执对应的 session UUID 不匹配"
                );
                if !complete {
                    // Claude records its session only after confirming the exact
                    // persisted user UUID. Finish an interrupted receipt locally.
                    self.receipts.mark_complete(
                        input.operation_id,
                        intent_fingerprint,
                        runtime_fingerprint,
                        thread_id,
                    )?;
                }
                return Ok(json!({
                    "id":session_id,
                    "sessionUuid":thread_id,
                    "operationId":input.operation_id,
                    "status":"created",
                    "replayed":true
                }));
            }
            bridge_storage::CreationReservation::Reserved => {}
        }

        let runtime = match self
            .prepare_claude_creation(&store, &target, input.choice)
            .await
        {
            Ok(runtime) => runtime,
            Err(reason) => {
                // Only initialization and read-only settings checks ran. No user
                // frame can be dispatched until the initialized owner returns.
                self.receipts.release_pending(
                    input.operation_id,
                    intent_fingerprint,
                    runtime_fingerprint,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(
                        "Claude preflight failed"
                    )),
                )?;
                return Err(reason);
            }
        };
        let owner_generation = runtime.owner_generation();
        let events = runtime.subscribe();
        let runtime = Arc::new(Mutex::new(runtime));
        self.claude_live_sessions.write().await.insert(
            session_id.clone(),
            ClaudeLiveOwner {
                session_uuid: input.operation_id,
                profile_identity: target.profile_identity.clone(),
                session_guard: String::new(),
                runtime: Arc::clone(&runtime),
            },
        );
        self.forward_claude_events(events);
        let message_uuid = Uuid::new_v4();
        if runtime
            .lock()
            .await
            .send_text_with_message_uuid(
                owner_generation,
                input.operation_id,
                Some(message_uuid),
                &input.text,
            )
            .await
            .is_err()
        {
            self.refresh_created_owner_guard(&store, &target, &session_id)
                .await;
            return Ok(json!({
                "id":session_id,
                "sessionUuid":input.operation_id,
                "ownerGeneration":owner_generation,
                "operationId":input.operation_id,
                "status":"unknown",
                "replayed":false
            }));
        }

        let detail = store.wait_for_created_message(&target, message_uuid).await;
        let Some(detail) = detail else {
            self.refresh_created_owner_guard(&store, &target, &session_id)
                .await;
            return Ok(json!({
                "id":session_id,
                "sessionUuid":input.operation_id,
                "ownerGeneration":owner_generation,
                "operationId":input.operation_id,
                "status":"unknown",
                "replayed":false
            }));
        };
        if let Some(owner) = self.claude_live_sessions.write().await.get_mut(&session_id) {
            owner.session_guard = detail.session_guard.clone();
        }
        let receipts = self.receipts.clone();
        tokio::task::spawn_blocking(move || {
            receipts.record_created(
                input.operation_id,
                intent_fingerprint,
                runtime_fingerprint,
                input.operation_id,
            )?;
            receipts.mark_complete(
                input.operation_id,
                intent_fingerprint,
                runtime_fingerprint,
                input.operation_id,
            )
        })
        .await
        .context("Claude 创建完成回执任务失败")??;
        Ok(json!({
            "id":session_id,
            "sessionUuid":input.operation_id,
            "ownerGeneration":owner_generation,
            "operationId":input.operation_id,
            "status":"created",
            "replayed":false,
            "runtimeStatus":runtime.lock().await.status(),
            "session":detail.session
        }))
    }

    async fn refresh_created_owner_guard(
        &self,
        store: &ClaudeCliStore,
        target: &bridge_providers::ClaudeCreateTarget,
        session_id: &str,
    ) {
        let store = store.clone();
        let target = target.clone();
        if let Ok(Ok(Some(detail))) =
            tokio::task::spawn_blocking(move || store.created_detail(&target)).await
            && let Some(owner) = self.claude_live_sessions.write().await.get_mut(session_id)
        {
            owner.session_guard = detail.session_guard;
        }
    }

    async fn claude_history(&self, value: Value) -> Result<Value> {
        ensure!(
            !value.get("target").is_some_and(Value::is_null),
            "Claude 历史请求无效"
        );
        let input: ClaudeHistoryRequest =
            serde_json::from_value(value).context("Claude 历史请求无效")?;
        ensure!(
            !input.id.trim().is_empty() && input.id.len() <= 512,
            "Claude 会话标识无效"
        );
        ensure!(
            input
                .before
                .as_deref()
                .is_none_or(|before| before.len() <= 4_096 && !before.chars().any(char::is_control)),
            "Claude 历史游标无效"
        );
        let limit = input.limit.unwrap_or(20);
        ensure!((1..=100).contains(&limit), "Claude 历史分页大小无效");
        #[cfg(all(windows, target_arch = "x86_64"))]
        if input
            .id
            .starts_with(bridge_providers::claude_desktop::PREFIX)
        {
            ensure!(input.target.is_none(), "Claude Desktop 仅支持本机读取");
            return self
                .claude_desktop
                .read(bridge_providers::claude_desktop::Read::Detail {
                    id: input.id,
                    before: input.before,
                    limit,
                })
                .await;
        }
        if let Some(target) = input.target {
            return self
                .remote_claude_history(
                    target,
                    bridge_transport::ClaudeRead::History {
                        id: input.id,
                        before: input.before,
                        limit,
                    },
                )
                .await;
        }
        let store = ClaudeCliStore::from_environment();
        ensure!(
            !input.id.starts_with("claude:remote-"),
            "请指定原来的 Claude 远端入口"
        );
        tokio::task::spawn_blocking(move || -> Result<Value> {
            Ok(serde_json::to_value(store.detail(
                &input.id,
                input.before.as_deref(),
                limit,
            )?)?)
        })
        .await
        .context("Claude 历史任务失败")?
    }

    async fn claude_live_owner(&self, id: &str, generation: Uuid) -> Result<ClaudeLiveOwner> {
        let session = claude_native_id(id).context("Claude 会话标识无效")?;
        let owner = self
            .claude_live_sessions
            .read()
            .await
            .get(id)
            .cloned()
            .context("Claude 会话尚未由当前桌面进程显式恢复")?;
        ensure!(
            owner.session_uuid == session
                && owner.runtime.lock().await.owner_generation() == generation,
            "Claude live owner 已变化，请重新恢复会话"
        );
        Ok(owner)
    }

    async fn claude_session_models(&self, value: Value) -> Result<Value> {
        let input: ClaudeSessionModelsRequest =
            serde_json::from_value(value).context("Claude 模型目录请求无效")?;
        ensure!(
            !input.id.trim().is_empty() && input.id.len() <= 512,
            "Claude 会话标识无效"
        );
        ensure!(!input.operation_id.is_nil(), "Claude 操作标识无效");
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let session_uuid = owner.session_uuid;
        let source = owner
            .runtime
            .lock()
            .await
            .session_models(input.operation_id)
            .await?;
        self.claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let mut response = serde_json::to_value(&source.catalog)?;
        response["currentModel"] = json!(source.applied.model);
        response["currentEffort"] = json!(source.applied.effort);
        response["cache"] =
            json!({"identity":claude_models::identity(&owner, &source)?,"state":"live"});
        response["sessionUuid"] = json!(session_uuid.to_string());
        response["ownerGeneration"] = json!(input.owner_generation.to_string());
        response["operationId"] = json!(input.operation_id.to_string());
        response["status"] = json!("ready");
        Ok(response)
    }

    async fn claude_session_resume(&self, value: Value) -> Result<Value> {
        let input: ClaudeSessionResumeRequest =
            serde_json::from_value(value).context("Claude 恢复请求无效")?;
        ensure!(
            !input.id.trim().is_empty() && input.id.len() <= 512,
            "Claude 会话标识无效"
        );
        ensure!(!input.operation_id.is_nil(), "Claude 操作标识无效");
        ensure!(
            valid_claude_guard(&input.profile_identity) && valid_claude_guard(&input.session_guard),
            "Claude 恢复身份凭据无效"
        );
        let _write = self.acquire_write_gate().await;
        let _resume = self.claude_resume_lock.lock().await;
        #[cfg(windows)]
        ensure!(
            self.native_accounts.pending()?.is_none(),
            "请先核对上次接入切换"
        );
        let existing = self
            .claude_live_sessions
            .read()
            .await
            .get(&input.id)
            .cloned();
        if let Some(owner) = existing {
            let status = owner.runtime.lock().await.status();
            ensure!(
                status != ClaudeRuntimeStatus::Closing,
                "Claude 正在释放，请稍后重试"
            );
            if !matches!(
                status,
                ClaudeRuntimeStatus::Exited | ClaudeRuntimeStatus::Failed
            ) {
                ensure!(
                    owner.profile_identity == input.profile_identity
                        && owner.session_guard == input.session_guard,
                    "Claude live owner 与当前历史身份不匹配"
                );
                return Ok(claude_owner_response(
                    owner.session_uuid,
                    owner.runtime.lock().await.owner_generation(),
                    input.operation_id,
                    "ready",
                    true,
                ));
            }
            self.claude_live_sessions.write().await.remove(&input.id);
            let _ = owner.runtime.lock().await.close().await;
        }

        let Some(native_id) = claude_native_id(&input.id) else {
            anyhow::bail!("仅支持本机 Claude Code CLI 会话");
        };
        let fingerprint = claude_operation_fingerprint(
            native_id,
            None,
            "resume",
            Some(&input.profile_identity),
            Some(&input.session_guard),
            None,
        )?;
        let receipts = self.receipts.clone();
        let operation_id = input.operation_id;
        let reservation = tokio::task::spawn_blocking(move || {
            receipts.reserve_claude_operation(native_id, operation_id, "resume", fingerprint)
        })
        .await
        .context("Claude 恢复回执任务失败")??;
        match reservation {
            ClaudeOperationReceipt::Unknown => {
                return Ok(claude_operation_response(
                    native_id,
                    input.operation_id,
                    "unknown",
                    false,
                ));
            }
            ClaudeOperationReceipt::Accepted => {
                anyhow::bail!("此 Claude 恢复操作已完成；请重新读取详情并显式恢复")
            }
            ClaudeOperationReceipt::Rejected => {
                anyhow::bail!("此 Claude 恢复操作已被拒绝；请重新读取详情并显式恢复")
            }
            ClaudeOperationReceipt::Reserved => {}
        }

        let store = ClaudeCliStore::from_environment();
        let id = input.id.clone();
        let profile_identity = input.profile_identity.clone();
        let session_guard = input.session_guard.clone();
        let target = match tokio::task::spawn_blocking(move || {
            store.verify_resume_target(&id, &profile_identity, &session_guard)
        })
        .await
        .context("Claude 身份核验任务失败")?
        {
            Ok(target) => target,
            Err(error) => {
                finish_claude_receipt(
                    self.receipts.clone(),
                    native_id,
                    input.operation_id,
                    "resume",
                    fingerprint,
                    ClaudeOperationReceipt::Rejected,
                )
                .await?;
                return Err(error);
            }
        };
        ensure!(
            target.session.native_id == native_id,
            "Claude 会话 UUID 不匹配"
        );
        let runtime = match ClaudeCliRuntime::launch(target).await {
            Ok(runtime) => runtime,
            Err(error) => {
                finish_claude_receipt(
                    self.receipts.clone(),
                    native_id,
                    input.operation_id,
                    "resume",
                    fingerprint,
                    ClaudeOperationReceipt::Rejected,
                )
                .await?;
                return Err(error);
            }
        };
        let owner_generation = runtime.owner_generation();
        let events = runtime.subscribe();
        let runtime = Arc::new(Mutex::new(runtime));
        self.claude_live_sessions.write().await.insert(
            input.id.clone(),
            ClaudeLiveOwner {
                session_uuid: native_id,
                profile_identity: input.profile_identity,
                session_guard: input.session_guard,
                runtime: Arc::clone(&runtime),
            },
        );
        self.forward_claude_events(events);
        if let Err(error) = finish_claude_receipt(
            self.receipts.clone(),
            native_id,
            input.operation_id,
            "resume",
            fingerprint,
            ClaudeOperationReceipt::Accepted,
        )
        .await
        {
            self.claude_live_sessions.write().await.remove(&input.id);
            let _ = runtime.lock().await.close().await;
            return Err(error);
        }
        Ok(claude_owner_response(
            native_id,
            owner_generation,
            input.operation_id,
            "ready",
            false,
        ))
    }

    async fn claude_session_send(&self, value: Value) -> Result<Value> {
        let input: ClaudeSessionSendRequest =
            serde_json::from_value(value).context("Claude 发送请求无效")?;
        ensure!(
            !input.id.trim().is_empty() && input.id.len() <= 512,
            "Claude 会话标识无效"
        );
        ensure!(!input.operation_id.is_nil(), "Claude 操作标识无效");
        bridge_providers::claude_control::validate_message(&input.text, &input.plugins)?;
        let _write = self.acquire_write_gate().await;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let intent = serde_json::to_string(&(&input.text, &input.plugins))?;
        let fingerprint = claude_operation_fingerprint(
            owner.session_uuid,
            Some(input.owner_generation),
            "send",
            Some(&owner.profile_identity),
            Some(&owner.session_guard),
            Some(&intent),
        )?;
        let reservation = reserve_claude_receipt(
            self.receipts.clone(),
            owner.session_uuid,
            input.operation_id,
            "send",
            fingerprint,
        )
        .await?;
        match reservation {
            ClaudeOperationReceipt::Unknown => {
                return Ok(claude_operation_response(
                    owner.session_uuid,
                    input.operation_id,
                    "unknown",
                    false,
                ));
            }
            ClaudeOperationReceipt::Accepted => {
                return Ok(claude_operation_response(
                    owner.session_uuid,
                    input.operation_id,
                    "accepted",
                    true,
                ));
            }
            ClaudeOperationReceipt::Rejected => {
                return Ok(claude_operation_response(
                    owner.session_uuid,
                    input.operation_id,
                    "rejected",
                    true,
                ));
            }
            ClaudeOperationReceipt::Reserved => {}
        }
        let runtime = owner.runtime.lock().await;
        let outcome = if runtime.status() == ClaudeRuntimeStatus::Idle {
            runtime
                .send_message(
                    input.owner_generation,
                    input.operation_id,
                    input.text,
                    input.plugins,
                )
                .await
        } else {
            Ok(false)
        };
        drop(runtime);
        if matches!(outcome, Ok(false)) {
            finish_claude_receipt(
                self.receipts.clone(),
                owner.session_uuid,
                input.operation_id,
                "send",
                fingerprint,
                ClaudeOperationReceipt::Rejected,
            )
            .await?;
            return Ok(claude_operation_response(
                owner.session_uuid,
                input.operation_id,
                "rejected",
                false,
            ));
        }
        if outcome.is_err() {
            return Ok(claude_operation_response(
                owner.session_uuid,
                input.operation_id,
                "unknown",
                false,
            ));
        }
        finish_claude_receipt(
            self.receipts.clone(),
            owner.session_uuid,
            input.operation_id,
            "send",
            fingerprint,
            ClaudeOperationReceipt::Accepted,
        )
        .await?;
        Ok(claude_operation_response(
            owner.session_uuid,
            input.operation_id,
            "accepted",
            false,
        ))
    }

    async fn claude_session_stop(&self, value: Value) -> Result<Value> {
        let input: ClaudeSessionStopRequest =
            serde_json::from_value(value).context("Claude 停止请求无效")?;
        ensure!(
            !input.id.trim().is_empty() && input.id.len() <= 512,
            "Claude 会话标识无效"
        );
        ensure!(!input.operation_id.is_nil(), "Claude 操作标识无效");
        let _write = self.acquire_write_gate().await;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let fingerprint = claude_operation_fingerprint(
            owner.session_uuid,
            Some(input.owner_generation),
            "stop",
            Some(&owner.profile_identity),
            Some(&owner.session_guard),
            None,
        )?;
        let reservation = reserve_claude_receipt(
            self.receipts.clone(),
            owner.session_uuid,
            input.operation_id,
            "stop",
            fingerprint,
        )
        .await?;
        match reservation {
            ClaudeOperationReceipt::Unknown => {
                return Ok(claude_operation_response(
                    owner.session_uuid,
                    input.operation_id,
                    "unknown",
                    false,
                ));
            }
            ClaudeOperationReceipt::Accepted => {
                return Ok(claude_operation_response(
                    owner.session_uuid,
                    input.operation_id,
                    "accepted",
                    true,
                ));
            }
            ClaudeOperationReceipt::Rejected => {
                return Ok(claude_operation_response(
                    owner.session_uuid,
                    input.operation_id,
                    "rejected",
                    true,
                ));
            }
            ClaudeOperationReceipt::Reserved => {}
        }
        if !matches!(
            owner.runtime.lock().await.status(),
            ClaudeRuntimeStatus::Running | ClaudeRuntimeStatus::ApprovalRequired
        ) {
            finish_claude_receipt(
                self.receipts.clone(),
                owner.session_uuid,
                input.operation_id,
                "stop",
                fingerprint,
                ClaudeOperationReceipt::Rejected,
            )
            .await?;
            return Ok(claude_operation_response(
                owner.session_uuid,
                input.operation_id,
                "rejected",
                false,
            ));
        }
        if owner
            .runtime
            .lock()
            .await
            .interrupt(input.owner_generation, input.operation_id)
            .await
            .is_err()
        {
            return Ok(claude_operation_response(
                owner.session_uuid,
                input.operation_id,
                "unknown",
                false,
            ));
        }
        finish_claude_receipt(
            self.receipts.clone(),
            owner.session_uuid,
            input.operation_id,
            "stop",
            fingerprint,
            ClaudeOperationReceipt::Accepted,
        )
        .await?;
        Ok(claude_operation_response(
            owner.session_uuid,
            input.operation_id,
            "accepted",
            false,
        ))
    }

    fn forward_claude_events(
        &self,
        mut events: tokio::sync::broadcast::Receiver<ClaudeRuntimeEvent>,
    ) {
        let app = self.live_event_app.clone();
        let sessions = Arc::downgrade(&self.claude_live_sessions);
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) if event.status == ClaudeRuntimeStatus::Exited => {
                        if let Some(sessions) = sessions.upgrade() {
                            let id = format!("claude:local:{}", event.session_id);
                            let current = sessions.read().await.get(&id).cloned();
                            if let Some(owner) = current
                                && owner.runtime.lock().await.owner_generation()
                                    == event.owner_generation
                            {
                                let mut live = sessions.write().await;
                                if live
                                    .get(&id)
                                    .is_some_and(|row| Arc::ptr_eq(&row.runtime, &owner.runtime))
                                {
                                    live.remove(&id);
                                }
                            }
                        }
                        Self::emit_claude_live_event(&app, event);
                        break;
                    }
                    Ok(event) => Self::emit_claude_live_event(&app, event),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    fn emit_claude_live_event(
        app: &Arc<StdRwLock<Option<tauri::AppHandle>>>,
        event: ClaudeRuntimeEvent,
    ) {
        let Ok(slot) = app.read() else {
            return;
        };
        let Some(app) = slot.as_ref() else {
            return;
        };
        let _ = app.emit(
            "bridge:claude-live",
            json!({
                "sessionUuid":event.session_id.to_string(),
                "ownerGeneration":event.owner_generation.to_string(),
                "status":event.status,
            }),
        );
    }

    async fn codex_session_skip_question(&self, value: Value) -> Result<Value> {
        let input: CodexSessionSkipQuestionRequest =
            serde_json::from_value(value).context("异步问题跳过请求无效")?;
        let _write = self.acquire_write_gate().await;
        let pending = self.desktop_questions(input.thread).await?;
        let request = pending.request(&input.request_id)?;
        ensure!(
            request["params"]["questions"]
                .as_array()
                .is_some_and(|questions| {
                    questions
                        .iter()
                        .any(|question| question["id"] == input.question_id)
                }),
            "此问题已处理或已过期"
        );
        self.receipts
            .skip_async_question(&pending.owner, &input.request_id, &input.question_id)?;
        Self::emit_live_event(&self.live_event_app, input.thread);
        Ok(json!({
            "thread":input.thread,
            "requestId":input.request_id,
            "questionId":input.question_id,
            "status":"skipped"
        }))
    }

    async fn codex_session_answer(&self, value: Value) -> Result<Value> {
        let input: CodexSessionAnswerRequest =
            serde_json::from_value(value).context("异步问题回应请求无效")?;
        ensure!(
            !input.request_id.trim().is_empty()
                && input.request_id.len() <= 1_024
                && !input.request_id.chars().any(char::is_control),
            "异步问题请求标识无效"
        );
        let _write = self.acquire_write_gate().await;
        let pending = self.desktop_questions(input.thread).await?;
        let request = pending.request(&input.request_id)?;
        let (submission, operation) =
            prepare_async_question_answer(input.thread, request, input.answers)?;
        let delivery = submit(
            pending.live.as_ref(),
            self.receipts.as_ref(),
            &pending.owner,
            submission,
            operation,
        )
        .await?;
        Ok(json!({
            "thread":input.thread,
            "requestId":input.request_id,
            "status":delivery
        }))
    }

    async fn live_session(&self, thread: Uuid) -> Result<Arc<LiveCodexThread>> {
        self.live_sessions
            .read()
            .await
            .get(&thread)
            .cloned()
            .with_context(|| "请先明确恢复此 Codex 会话".to_owned())
    }

    async fn client_inventory(&self) -> Result<Value> {
        let directory = self.directory.clone();
        let legacy = self.legacy_data_dir.clone();
        let home = self.default_home.parent().map(Path::to_owned);
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let codex_home = self
            .local_profiles()
            .account_home("desktop")
            .ok()
            .map(|identity| PathBuf::from(identity.canonical_path));
        let inventory = tokio::task::spawn_blocking(move || {
            let mut inventory = crate::client_inventory::snapshot(&directory, legacy.as_deref());
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            if let Some(home) = codex_home {
                codex_hosted::project(&mut inventory, &home, &directory);
            }
            if let Some(home) = home {
                crate::client_inventory::include_antigravity(&mut inventory, &home);
            }
            inventory
        })
        .await
        .context("客户端扫描失败")?;
        #[cfg(all(windows, target_arch = "x86_64"))]
        let inventory = self.claude_desktop.project(inventory);
        Ok(inventory)
    }

    fn local_profiles(&self) -> ClientProfiles {
        ClientProfiles {
            directory: self.directory.clone(),
            legacy: self.legacy_data_dir.clone(),
            default_home: self.default_home.clone(),
            wsl_supported: self.remote.supports_wsl(),
        }
    }

    async fn client_profiles(&self, value: Value) -> Result<Value> {
        #[cfg(windows)]
        if value["kind"] == "wsl-cli" {
            return crate::wsl_profiles::register(
                self.local_profiles(),
                &self.remote,
                value,
                self.write_gate.clone(),
            )
            .await;
        }
        let operation = value["operation"].as_str();
        let program_change = matches!(operation, Some("set-application" | "scan-codex"));
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if program_change {
            ensure!(
                !self.receipts.has_pending_codex_writes()?,
                "请先核对未完成的 Codex 操作"
            );
            let profiles = self.local_profiles();
            let scope = api_accounts::scope(&profiles, "desktop")?;
            ensure!(
                self.receipts.pending_codex_launch(scope)?.is_none(),
                "请先核对未完成的 Codex 启动"
            );
        }
        let write = if program_change || matches!(operation, Some("save" | "remove")) {
            Some(self.acquire_write_gate().await)
        } else {
            None
        };
        #[cfg(windows)]
        if program_change {
            ensure!(
                self.native_accounts.pending()?.is_none(),
                "请先核对上次接入切换"
            );
            if operation == Some("scan-codex") || value["family"] == "codex" {
                ensure!(
                    !self.receipts.has_pending_codex_writes()?,
                    "请先核对上次接入切换"
                );
            }
            #[cfg(target_arch = "x86_64")]
            if value["family"] == "claude" {
                ensure!(
                    !self.claude_desktop.in_use(),
                    "请先停用 Claude Desktop 接入"
                );
            }
        }
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        let busy = self.zcode_login.has_pending()? || self.zcode_relay.lock().await.is_some();
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        let busy = false;
        let profiles = self.local_profiles();
        tokio::task::spawn_blocking(move || {
            let _write = write;
            profiles.handle(value, busy)
        })
        .await?
    }

    async fn harness(&self, value: Value) -> Result<Value> {
        // The first status read may import a legacy configuration.
        let write = self.acquire_write_gate().await;
        #[cfg(windows)]
        {
            let app = self.live_event_app.read().ok().and_then(|app| app.clone());
            self.harness_web
                .action(self.local_profiles(), app, value, write)
                .await
        }
        #[cfg(not(windows))]
        {
            let directory = self.directory.clone();
            let legacy = self.legacy_data_dir.clone();
            tokio::task::spawn_blocking(move || {
                let _write = write;
                crate::harness::action(&directory, legacy.as_deref(), value)
            })
            .await?
        }
    }

    fn zcode_user_home(&self) -> Result<&Path> {
        self.default_home.parent().context("无法确定默认用户目录")
    }

    fn zcode_official_link_path(&self) -> PathBuf {
        self.directory.root().join("zcode-official.json")
    }

    fn zcode_official_legacy_link(&self) -> Result<Option<String>> {
        let Some(legacy_data_dir) = self.legacy_data_dir.as_deref() else {
            return Ok(None);
        };
        let _ = crate::zcode_mid::read_local_mid(Some(legacy_data_dir), self.zcode_user_home()?)?;
        read_saved_link(&legacy_data_dir.join("zcode-official.json"))
    }

    fn zcode_official_response(&self, link: Option<bridge_zcode::RemoteLink>) -> Value {
        match link {
            Some(link) => json!({
                "configured":true,
                "url":link.url,
                "sid":link.sid,
                "mid":link.mid,
                "localMidVerified":true
            }),
            None => json!({
                "configured":false,
                "url":"",
                "sid":"",
                "mid":"",
                "localMidVerified":false
            }),
        }
    }

    fn zcode_official_parse_link(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("ZCode 官方远控链接请求无效")?;
        ensure!(
            fields.len() == 1 && fields.contains_key("link"),
            "ZCode 官方远控链接请求包含不支持的字段"
        );
        let raw = value["link"].as_str().context("ZCode 官方远控链接无效")?;
        let link = verify_link(
            raw,
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?;
        Ok(self.zcode_official_response(Some(link)))
    }

    async fn zcode_official_save_link(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("ZCode 官方远控链接请求无效")?;
        ensure!(
            fields.len() == 1 && fields.contains_key("link"),
            "ZCode 官方远控链接请求包含不支持的字段"
        );
        let raw = value["link"].as_str().context("ZCode 官方远控链接无效")?;
        let link = verify_link(
            raw,
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?;
        let _write = self.acquire_write_gate().await;
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        ensure!(
            !self.zcode_login.has_pending()?,
            "请先完成或取消当前 ZCode 登录，再更换远控链接"
        );
        ensure!(
            self.zcode_relay.lock().await.is_none(),
            "请先断开当前 ZCode 官方远控，再更换远控链接"
        );
        write_saved_link(&self.zcode_official_link_path(), &link)?;
        Ok(self.zcode_official_response(Some(link)))
    }

    fn zcode_official_read_link(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 官方远控链接读取不接受客户端参数");
        let raw = read_saved_link(&self.zcode_official_link_path())?
            .or(self.zcode_official_legacy_link()?);
        let Some(raw) = raw else {
            return Ok(self.zcode_official_response(None));
        };
        let link = verify_link(
            &raw,
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?;
        Ok(self.zcode_official_response(Some(link)))
    }

    fn zcode_official_auth_status(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 官方登录状态读取不接受客户端参数");
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let status = bridge_storage::read_zcode_login_status(
                &bridge_storage::zcode_login_path(self.directory.root()),
            )?;
            Ok(json!({
                "configured": status.configured,
                "provider": status.provider,
                "name": status.name,
                "secureStorage": match std::env::consts::OS {
                    "windows" => "windows-dpapi",
                    "linux" => "linux-secret-service",
                    _ => "macos-profile-vault",
                },
                "reason": if status.configured { "Rust 安全存储中存在官方登录" } else { "尚未保存 Rust 官方登录" }
            }))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            Ok(json!({
                "configured": false,
                "provider": null,
                "name": null,
                "secureStorage": "unsupported",
                "reason": "当前平台尚未接入 Rust ZCode 官方登录安全存储"
            }))
        }
    }

    async fn zcode_official_login_status(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 登录状态读取不接受客户端参数");
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let connection = self.current_zcode_relay().await;
            let mut status = self
                .zcode_login
                .status(&self.directory, connection.is_some())?;
            if let Some(relay) = connection.as_ref() {
                status["relayGeneration"] = json!(relay.reader.relay_generation());
            }
            Ok(status)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            Ok(json!({
                "supported":false,
                "state":"idle",
                "flowId":null,
                "configured":false,
                "connected":false
            }))
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    async fn zcode_official_login_start(&self, app: tauri::AppHandle) -> Result<Value> {
        let _write = self.acquire_write_gate().await;
        ensure!(
            self.zcode_relay.lock().await.is_none(),
            "请先断开 ZCode 官方远控，再重新登录"
        );
        let raw = read_saved_link(&self.zcode_official_link_path())?
            .context("请先保存此电脑的 ZCode 官方远控链接")?;
        let link = verify_link(
            &raw,
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?;
        self.zcode_login.start(&app, &self.directory, link)
    }

    async fn zcode_official_login_cancel(&self, value: Value) -> Result<Value> {
        let fields = value.as_object().context("ZCode 登录取消请求无效")?;
        ensure!(
            fields.len() == 1 && fields.contains_key("flowId"),
            "ZCode 登录取消请求包含不支持的字段"
        );
        let flow_id = fields["flowId"]
            .as_str()
            .context("ZCode 登录流程标识无效")?
            .parse::<Uuid>()
            .context("ZCode 登录流程标识无效")?;
        ensure!(!flow_id.is_nil(), "ZCode 登录流程标识无效");
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let _write = self.acquire_write_gate().await;
            let connected = self.zcode_relay.lock().await.is_some();
            self.zcode_login
                .cancel(&self.directory, flow_id)
                .map(|mut status| {
                    status["connected"] = json!(connected);
                    status
                })
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = flow_id;
            bail!("当前平台尚未接入 Rust ZCode 官方登录")
        }
    }

    fn zcode_official_prepare(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 官方连接准备不接受客户端参数");
        let link_value = self.zcode_official_read_link(Value::Null)?;
        ensure!(
            link_value["configured"] == true,
            "请先保存此电脑的 ZCode 官方远控链接"
        );
        let raw_link = link_value["url"]
            .as_str()
            .context("ZCode 官方远控链接缺失")?;
        let link = verify_link(
            raw_link,
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?;
        let local_mid = crate::zcode_mid::read_local_mid(
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?
        .context("无法读取受信的本机 ZCode MID")?;
        link.require_local_mid(&local_mid)?;
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let status = bridge_storage::read_zcode_login_status(
                &bridge_storage::zcode_login_path(self.directory.root()),
            )?;
            Ok(json!({
                "ready": status.configured,
                "sid": link.sid,
                "mid": link.mid,
                "localMidVerified": true,
                "ticketRequested": false,
                "networkContacted": false
            }))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = (link, local_mid);
            bail!("当前平台尚未接入 Rust ZCode 官方 Relay")
        }
    }

    async fn zcode_official_connect(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 官方连接不接受客户端参数");
        let _write = self.acquire_write_gate().await;
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        ensure!(
            !self.zcode_login.has_pending()?,
            "请先完成或取消当前 ZCode 登录，再连接官方远控"
        );
        if let Some(relay) = self.current_zcode_relay().await.as_ref() {
            return Ok(zcode_connection_response(relay.reader.owner()));
        }
        let link_value = self.zcode_official_read_link(Value::Null)?;
        ensure!(
            link_value["configured"] == true,
            "请先保存 ZCode 官方远控链接"
        );
        let raw_link = link_value["url"]
            .as_str()
            .context("ZCode 官方远控链接缺失")?;
        let link = verify_link(
            raw_link,
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?;
        let local_mid = crate::zcode_mid::read_local_mid(
            self.legacy_data_dir.as_deref(),
            self.zcode_user_home()?,
        )?
        .context("无法读取受信的本机 ZCode MID")?;
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let login_path = bridge_storage::zcode_login_path(self.directory.root());
            let login = ZcodeLoginWriteGuard::capture(&login_path)?;
            let jwt = bridge_storage::with_zcode_login(&login_path, |secret| {
                secret.with_jwt(|value| OfficialJwt::new(value.to_owned()))
            })??;
            let ticket = OfficialHttp::new(Duration::from_secs(45))?
                .prepare(&jwt, &link, &local_mid)
                .await?;
            drop(jwt);
            login.verify_current(&login_path)?;
            ensure!(
                self.zcode_official_read_link(Value::Null)?["url"] == raw_link,
                "ZCode 官方远控链接已变化"
            );
            let mut guard = self.zcode_owner_guard.lock().await;
            let connector = RelayConnector::new(Duration::from_secs(45))?;
            let connection = connector
                .connect(ticket, &link, &local_mid, &mut guard)
                .await?;
            let epoch = connection.attempt().epoch().clone();
            let bootstrapped = match connection
                .bootstrap(&mut guard, Duration::from_secs(45))
                .await
            {
                Ok(bootstrapped) => bootstrapped,
                Err(error) => {
                    guard.terminate(&epoch, RelayTermination::HandshakeRejected);
                    return Err(error.into());
                }
            };
            let relay = match VerifiedAgentRelay::connect(
                bootstrapped,
                &link,
                &local_mid,
                &mut guard,
                &self.zcode_client_id,
                Duration::from_secs(45),
            )
            .await
            {
                Ok(relay) => relay,
                Err(error) => {
                    guard.terminate(&epoch, RelayTermination::HandshakeRejected);
                    return Err(error.into());
                }
            };
            let result = zcode_connection_response(relay.owner());
            drop(guard);
            self.monitor_zcode_relay(relay, login).await?;
            Ok(result)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = (link, local_mid);
            bail!("当前平台尚未接入 Rust ZCode 官方 Relay")
        }
    }

    async fn zcode_official_read(
        &self,
        history: Option<bridge_zcode::RemoteHistoryOptions>,
    ) -> Result<Value> {
        let mut connection = self.current_zcode_relay().await;
        let relay = connection.as_ref().context("请先连接 ZCode 官方远控")?;
        let response = match history {
            Some(options) => relay
                .reader
                .history_page(options)
                .await
                .map(serde_json::to_value),
            None => relay.reader.browse().await.map(serde_json::to_value),
        };
        self.check_zcode_binding(&mut connection).await;
        let value = response??;
        ensure!(
            connection.is_some(),
            bridge_zcode::RemoteHistoryError::RelayChanged
        );
        Ok(value)
    }

    async fn zcode_official_disconnect(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 官方断开不接受客户端参数");
        let _write = self.acquire_write_gate().await;
        let relay = self.zcode_relay.lock().await.take();
        if let Some(relay) = relay {
            let epoch = relay.reader.owner().epoch().clone();
            drop(relay);
            let mut guard = self.zcode_owner_guard.lock().await;
            guard.terminate(&epoch, RelayTermination::Disconnected);
        }
        Ok(json!({"ready":true,"connected":false,"readOnly":true}))
    }

    async fn zcode_official_forget(&self, value: Value) -> Result<Value> {
        ensure!(value.is_null(), "ZCode 官方登出不接受客户端参数");
        let _write = self.acquire_write_gate().await;
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let status = self.zcode_login.status(&self.directory, false)?;
            if let Some(flow_id) = status["flowId"].as_str() {
                let flow_id = flow_id.parse::<Uuid>().context("ZCode 登录流程标识无效")?;
                let _ = self.zcode_login.cancel(&self.directory, flow_id)?;
            }
            if let Some(relay) = self.zcode_relay.lock().await.take() {
                let epoch = relay.reader.owner().epoch().clone();
                drop(relay);
                self.zcode_owner_guard
                    .lock()
                    .await
                    .terminate(&epoch, RelayTermination::Disconnected);
            }
            let path = bridge_storage::zcode_login_path(self.directory.root());
            let guard = ZcodeLoginWriteGuard::capture(&path)?;
            bridge_storage::clear_zcode_login_guarded(&path, &guard)?;
            self.zcode_login.status(&self.directory, false)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            bail!("当前平台尚未接入 Rust ZCode 官方登录")
        }
    }

    async fn action(&self, action: &str, mut value: Value) -> Result<Value> {
        let directory = &self.directory;
        match action {
            "snapshot" => self.snapshot().await,
            "cloudStatus" | "cloud" => cloud::action(self, action, value).await,
            "checkUpdate" | "skipUpdate" | "updateVersions" | "downloadUpdate" | "updateCache"
            | "installUpdate" => {
                let _write = if action == "installUpdate" {
                    Some(self.acquire_write_gate().await)
                } else {
                    None
                };
                let app = self
                    .live_event_app
                    .read()
                    .ok()
                    .and_then(|slot| slot.clone());
                self.updates
                    .action(directory, app.as_ref(), action, value)
                    .await
            }
            "start" | "stop" | "pairing" | "devices" => gateway::action(self, action, value).await,
            "logs" => {
                let path = directory.root().join("gateway.log");
                let text = match std::fs::read_to_string(path) {
                    Ok(text) => text
                        .lines()
                        .rev()
                        .take(200)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(error) => return Err(error.into()),
                };
                Ok(json!({"text":text}))
            }
            "startupSettings" => {
                let enabled = take_login_startup_setting(&mut value)?;
                let auto_start = value
                    .as_object_mut()
                    .context("启动设置无效")?
                    .remove("autoStart")
                    .map(serde_json::from_value::<bool>)
                    .transpose()?;
                ensure!(
                    value.as_object().is_some_and(|fields| fields.is_empty()),
                    "登录启动设置含未知字段"
                );
                ensure!(
                    enabled.is_some() || auto_start.is_some(),
                    "启动设置不能为空"
                );
                let _write = self.acquire_write_gate().await;
                let _gateway = self.gateway.lock().await;
                let directory = self.directory.clone();
                tokio::task::spawn_blocking(move || {
                    if let Some(auto_start) = auto_start {
                        let mut profile = directory.read().context("请先设置登录密码")?;
                        profile.auto_start = auto_start;
                        directory.save(&profile)?;
                    }
                    if let Some(enabled) = enabled {
                        apply_login_startup(enabled)?;
                    }
                    let automatic = directory.configured() && directory.read()?.auto_start;
                    Ok(json!({"autoStart":automatic,"loginStartup":login_startup_snapshot()?}))
                })
                .await?
            }
            "accounts" => {
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                if value["action"] == "initializeDesktopRuntime" {
                    return self.codex_hosted_initialize(value).await;
                }
                #[cfg(windows)]
                if value["action"] == "cancelDesktopRuntimeInitialization" {
                    return self.codex_hosted_cancel_initialize(value).await;
                }
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                if value["action"] == "releaseDesktopRuntime" {
                    return self.codex_hosted_release(value).await;
                }
                if value.get("expectedRevision").is_some() {
                    self.api_archive_action(value).await
                } else if value.get("action").and_then(Value::as_str) == Some("details") {
                    self.account_details(value).await
                } else {
                    self.account_list_snapshot(value).await
                }
            }
            "codexPreflight" => self.codex_preflight(value).await,
            "zcodeOfficialParseLink" => self.zcode_official_parse_link(value),
            "zcodeOfficialSaveLink" => self.zcode_official_save_link(value).await,
            "zcodeOfficialReadLink" => self.zcode_official_read_link(value),
            "zcodeOfficialAuthStatus" => self.zcode_official_auth_status(value),
            "zcodeOfficialLoginStatus" => self.zcode_official_login_status(value).await,
            "zcodeOfficialLoginCancel" => self.zcode_official_login_cancel(value).await,
            "zcodeOfficialForget" => self.zcode_official_forget(value).await,
            "zcodeOfficialPrepare" => self.zcode_official_prepare(value),
            "zcodeOfficialConnect" => self.zcode_official_connect(value).await,
            "zcodeOfficialBrowse" => {
                ensure!(value.is_null(), "ZCode 远控会话列表不接受客户端参数");
                self.zcode_official_read(None).await
            }
            "zcodeOfficialHistory" => {
                self.zcode_official_read(Some(zcode_remote_history_options(value)?))
                    .await
            }
            "zcodeOfficialDisconnect" => self.zcode_official_disconnect(value).await,
            "harness" => self.harness(value).await,
            "readCredentials" => notification_credentials(directory.root(), value),
            "notificationWatches" => notification_watches(value),
            "testNotification" => self.test_notification(value).await,
            "webhookEndpoint" => {
                let _write = self.acquire_write_gate().await;
                let _lock = directory.lock()?;
                let (config, selected) =
                    save_webhook_endpoint(directory.root(), &value).map_err(notification_error)?;
                let mut result = notification_snapshot_value(directory.root())?;
                if let Value::Object(map) = &mut result {
                    if let Value::Object(webhook) = visible_webhook(&config) {
                        map.extend(webhook);
                    }
                    map.insert("selectedWebhookId".into(), Value::String(selected));
                }
                Ok(result)
            }
            "codexCatalog" => self.codex_catalog(value).await,
            "codexQuota" => self.codex_quota(value).await,
            "codexProfileSnapshot" => self.codex_profile_snapshot(value).await,
            "codexAccountSwitchPreflight" => self.codex_account_switch_preflight(value).await,
            "codexSessions" => self.codex_sessions(value).await,
            "codexHistory" => self.codex_history(value).await,
            "codexSubagents" => self.codex_subagents(value).await,
            "codexSessionStatus" => self.codex_session_status(value).await,
            "codexDiagnostics" => self.codex_diagnostics(value).await,
            "codexRevisions" => self.codex_revisions(value).await,
            "codexRemoteHosts" => self.codex_remote_hosts(value).await,
            "codexRemoteSessions" => self.codex_remote_sessions(value).await,
            "codexRemoteHistory" => self.codex_remote_history(value).await,
            "codexRemoteModelCatalog" => self.codex_remote_model_catalog(value).await,
            "codexRemoteObserve" => self.codex_remote_observe(value).await,
            "codexRemoteStop" => self.codex_remote_stop(value).await,
            "codexRemoteSend" => self.codex_remote_send(value).await,
            "codexRemoteCreation" => self.codex_remote_creation(value, false).await,
            "codexWslCreation" => self.codex_remote_creation(value, true).await,
            "wslTargets" => self.wsl_targets(value).await,
            "wslRunningDistributions" => self.wsl_running_distributions(value).await,
            "wslLegacyTargetPreview" => Ok(self.review_wsl_targets(value).await?.snapshot()),
            "codexWslSessions" => self.codex_wsl_sessions(value).await,
            "codexWslHistory" => self.codex_wsl_history(value).await,
            "codexWslObserve" => self.codex_wsl_observe(value).await,
            "codexWslStop" => self.codex_wsl_stop(value).await,
            "codexWslSend" => self.codex_wsl_send(value).await,
            "cliAccess" if value["action"] != "wslAccounts" => self.claude_cli_access(value).await,
            #[cfg(windows)]
            "cliAccess" => {
                crate::wsl_profiles::access(
                    self.local_profiles(),
                    &self.remote,
                    value,
                    self.write_gate.clone(),
                    wsl_import::Sources(self.native_accounts.clone()),
                )
                .await
            }
            "codexSessionCreationModels" => self.codex_creation_models(value).await,
            "codexCliCreation" => self.codex_cli_creation(value).await,
            "codexSessionCreate" => self.codex_session_create(value).await,
            "codexSessionResume" => self.codex_session_resume(value).await,
            "codexSessionDetach" => self.codex_session_detach(value).await,
            "codexSessionSend" => self.codex_session_send(value).await,
            "codexSessionContinueTask" => self.codex_session_continue(value).await,
            "codexSessionConnections" => {
                ensure!(value.is_null(), "读取 CLI 连接不接受参数");
                self.codex_connections()?.snapshot().await
            }
            "codexSessionRelease" => {
                let request = serde_json::from_value(value).context("CLI 释放请求无效")?;
                tokio::spawn(self.codex_connections()?.submit(request)).await?
            }
            "codexSessionModes" => self.codex_session_modes(value).await,
            "codexSessionGoal" => self.codex_session_goal(value).await,
            "codexSessionRename" => self.codex_session_rename(value).await,
            "codexSessionCompact" => self.codex_session_compact(value).await,
            "codexSessionArchive" => self.codex_session_archive(value).await,
            "codexSessionOrganization" => self.codex_session_organization(value).await,
            "codexSessionDelete" => self.codex_session_delete(value).await,
            "codexSessionStop" => self.codex_session_stop(value).await,
            "codexSessionApprovals" => self.codex_session_approvals(value).await,
            "codexSessionRespond" => self.codex_session_respond(value).await,
            "codexSessionQuestions" => self.codex_session_questions(value).await,
            "codexSessionAnswer" => self.codex_session_answer(value).await,
            "codexSessionSkipQuestion" => self.codex_session_skip_question(value).await,
            "codexSessionModelCatalog" => self.codex_session_model_catalog(value).await,
            "codexSessionModel" => self.codex_session_model(value).await,
            "codexSessionSkills" => self.codex_session_skills(value).await,
            "gitStatus" => self.git_status(value).await,
            "gitDiff" => self.git_diff(value).await,
            "gitHistory" => self.git_history(value).await,
            "gitCommitDetail" => self.git_commit_detail(value).await,
            "gitHistoricalDiff" => self.git_historical_diff(value).await,
            "gitBranches" => self.git_branches(value).await,
            "workspaceList" => self.workspace_list(value).await,
            "workspaceInfo" => self.workspace_info(value).await,
            "workspacePreview" => self.workspace_preview(value).await,
            "claudeSessions" => self.claude_sessions(value).await,
            "claudeSessionConnections" => {
                ensure!(value.is_null(), "读取 Claude Code 连接不接受参数");
                self.claude_connections(None).await
            }
            "claudeSessionRelease" => {
                let request = serde_json::from_value(value).context("Claude Code 释放请求无效")?;
                self.claude_connections(Some(request)).await
            }
            #[cfg(all(windows, target_arch = "x86_64"))]
            action
                if action.starts_with("claudeSession")
                    && value["id"].as_str().is_some_and(|id| {
                        id.starts_with(bridge_providers::claude_desktop::PREFIX)
                    }) =>
            {
                self.claude_desktop_control(action, value).await
            }
            "claudeRemoteSession" => self.claude_remote_session(value).await,
            "claudeSessionCreationModels" => self.claude_creation_models(value).await,
            "claudeSessionCreate" => self.claude_session_create(value).await,
            "claudeHistory" => self.claude_history(value).await,
            "claudeSessionModels" => self.claude_session_models(value).await,
            "claudeSessionSettings" => self.claude_session_settings(value).await,
            "claudeSessionRename" => self.claude_session_rename(value).await,
            "claudeSessionCompact" => self.claude_session_maintenance(value, None).await,
            "claudeSessionStatus" => self.claude_session_read(value, false).await,
            "claudeSessionSkills" => self.claude_session_read(value, true).await,
            "claudeSessionResume" => self.claude_session_resume(value).await,
            "claudeSessionSend" => self.claude_session_send(value).await,
            "claudeSessionStop" => self.claude_session_stop(value).await,
            "claudeSessionApprovals" => self.claude_session_approvals(value).await,
            "claudeSessionRespond" => self.claude_session_respond(value).await,
            "codexIdentity" => {
                ensure!(value.is_null(), "Codex 身份读取不接受客户端参数");
                let home = self.selected_codex_home()?;
                let snapshot = Codex::new(home.clone())
                    .with_account_source(Source::Desktop)
                    .verified_identity_snapshot()
                    .await?;
                ensure!(
                    self.selected_codex_home()? == home,
                    "Codex 目录已变化，请刷新身份"
                );
                Ok(serde_json::to_value(snapshot)?)
            }
            "language" => Ok(json!(directory.desktop_language()?)),
            "setLanguage" => {
                let _write = self.acquire_write_gate().await;
                let language = value.as_str().context("语言设置无效")?;
                directory.save_desktop_language(language)?;
                let app = self
                    .live_event_app
                    .read()
                    .ok()
                    .and_then(|slot| slot.clone());
                if let Some(app) = app
                    && let Err(error) = tray::relabel(&app, language == "en")
                {
                    eprintln!("无法更新托盘语言：{error}");
                }
                Ok(value)
            }
            "save" => gateway::save(self, value).await,
            "networkSettings" => gateway::network(self, value).await,
            "changePassword" => gateway::password(self, value).await,
            "authSettings" => gateway::auth(self, value).await,
            #[cfg(windows)]
            "desktopSessions"
                if matches!(
                    value["action"].as_str(),
                    Some("claude-quit-preview" | "claude-quit-confirm")
                ) =>
            {
                self.quit_claude(value).await
            }
            "desktopSessions" if value["action"] == "antigravity-management" => {
                antigravity::management(self, value).await
            }
            "desktopSessions"
                if value["provider"] == "antigravity"
                    && matches!(value["action"].as_str(), Some("accounts" | "account")) =>
            {
                antigravity::accounts(self, value).await
            }
            "desktopSessions" if dsh::is_plugin_action(&value) => self.dsh_action(value).await,
            "desktopSessions" if dsh::is_default_account(&value) => {
                if let Some(bound) = self.dsh_account(&value).await? {
                    return Ok(bound);
                }
                if value["action"] == "account" {
                    return self.client_models(value).await;
                }
                self.client_accounts(value).await
            }
            "desktopSessions" if value["action"] == "accounts" => self.client_accounts(value).await,
            "desktopSessions" if value["action"] == "account" => self.client_models(value).await,
            #[cfg(all(windows, target_arch = "x86_64"))]
            "desktopSessions" if claude_desktop::handles(&value) => {
                self.claude_desktop_action(value).await
            }
            "desktopSessions" if value["action"] == "toggle-client" => {
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                {
                    return self.codex_hosted_toggle(value).await;
                }
                #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
                {
                    codex_entry_toggle(&value)?;
                    bail!("桌面版不提供 Gateway 客户端接入控制")
                }
            }
            "desktopSessions" if value["action"] == "status" => {
                let (binding, plugin) = dsh::binding_status(directory)?;
                let status = json!({
                "gatewayRunning":false,
                "deepseekBinding":binding,
                "deepseekPlugin":plugin,
                "deepseekHome":"",
                "claudeWorkspace":"",
                "backends":{
                    "claude":{"connected":false},
                    "deepseek":{"connected":false}
                }
                });
                #[cfg(all(windows, target_arch = "x86_64"))]
                let status = self.claude_desktop.status(status, directory);
                Ok(status)
            }
            "desktopSessions" if value["action"] == "client-profiles" => {
                self.client_profiles(value).await
            }
            "desktopSessions" if value["action"] == "scan" => {
                let fields = value.as_object().context("客户端扫描请求无效")?;
                ensure!(
                    fields
                        .keys()
                        .all(|key| matches!(key.as_str(), "action" | "setup" | "inventoryOnly")),
                    "客户端扫描请求包含不支持的字段"
                );
                ensure!(
                    value["setup"].as_bool() == Some(false),
                    "桌面版不支持 Gateway 客户端设置"
                );
                ensure!(
                    value.get("inventoryOnly").is_none_or(Value::is_boolean),
                    "客户端扫描模式无效"
                );
                self.client_inventory().await
            }
            "desktopSessions" if matches!(value["action"].as_str(), Some("list" | "clients")) => {
                self.client_inventory().await
            }
            "open" => {
                let target = value.as_str().context("地址无效")?;
                if target == "data" {
                    open::that(directory.root())?;
                } else if self
                    .gateway
                    .lock()
                    .await
                    .running
                    .as_ref()
                    .is_some_and(|gateway| {
                        gateway.status()["urls"]
                            .as_array()
                            .is_some_and(|urls| urls.iter().any(|url| url == target))
                    })
                {
                    open::that(target)?;
                } else if let Some(url) =
                    desktop_external_url(target, &directory.desktop_language()?)
                {
                    open::that(url)?;
                } else {
                    bail!("桌面版不支持打开此地址")
                }
                Ok(Value::Null)
            }
            _ => bail!("Rust 预览版尚未提供此操作：{action}"),
        }
    }
}

fn claude_native_id(id: &str) -> Option<Uuid> {
    id.strip_prefix("claude:local:")
        .and_then(|value| Uuid::parse_str(value).ok())
        .filter(|value| !value.is_nil())
}

fn valid_claude_guard(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn claude_operation_fingerprint(
    session: Uuid,
    owner_generation: Option<Uuid>,
    kind: &str,
    profile_identity: Option<&str>,
    session_guard: Option<&str>,
    text: Option<&str>,
) -> Result<[u8; 32]> {
    let identity = serde_json::to_vec(&(
        session,
        owner_generation,
        kind,
        profile_identity,
        session_guard,
        text,
    ))?;
    Ok(Sha256::digest(identity).into())
}

async fn reserve_claude_receipt(
    receipts: Arc<Journal>,
    session: Uuid,
    operation: Uuid,
    kind: &'static str,
    fingerprint: [u8; 32],
) -> Result<ClaudeOperationReceipt> {
    tokio::task::spawn_blocking(move || {
        receipts.reserve_claude_operation(session, operation, kind, fingerprint)
    })
    .await
    .context("Claude 操作回执任务失败")?
}

async fn finish_claude_receipt(
    receipts: Arc<Journal>,
    session: Uuid,
    operation: Uuid,
    kind: &'static str,
    fingerprint: [u8; 32],
    outcome: ClaudeOperationReceipt,
) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        receipts.finish_claude_operation(session, operation, kind, fingerprint, outcome)
    })
    .await
    .context("Claude 操作回执任务失败")?
}

fn claude_operation_response(
    session: Uuid,
    operation: Uuid,
    status: &str,
    replayed: bool,
) -> Value {
    json!({
        "sessionUuid":session.to_string(),
        "operationId":operation,
        "status":status,
        "replayed":replayed,
    })
}

fn claude_owner_response(
    session: Uuid,
    owner_generation: Uuid,
    operation: Uuid,
    status: &str,
    replayed: bool,
) -> Value {
    json!({
        "sessionUuid":session.to_string(),
        "ownerGeneration":owner_generation.to_string(),
        "operationId":operation,
        "status":status,
        "replayed":replayed,
    })
}

async fn resolve_project_references(
    owner: &bridge_domain::CodexOwnerIdentity,
    references: Vec<workspace::ReferenceInput>,
) -> Result<Vec<bridge_domain::WorkspaceReference>> {
    if references.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(
        !owner.thread.cwd.as_str().is_empty(),
        "Codex 项目目录不可用或已变化"
    );
    let root = PathBuf::from(owner.thread.cwd.as_str());
    ensure!(root.is_absolute(), "Codex 项目目录不可用或已变化");
    tokio::task::spawn_blocking(move || workspace::resolve_references(Path::new(&root), references))
        .await
        .context("项目引用校验任务失败")?
        .map_err(anyhow::Error::msg)
}

fn wsl_running_snapshot(result: std::io::Result<Vec<String>>) -> Value {
    match result {
        Ok(distributions) if distributions.len() <= 64 => json!({
            "status":"ready",
            "distributions":distributions,
            "passive":true
        }),
        _ => json!({
            "status":"unknown",
            "distributions":[],
            "passive":true
        }),
    }
}

#[cfg(any(windows, test))]
pub(super) fn wsl_cli_environments_snapshot(
    provider: bridge_domain::WslProvider,
    targets: Vec<bridge_storage::WslProfile>,
    running: Option<&[String]>,
) -> Result<Value> {
    ensure!(targets.len() <= 32, "WSL CLI 环境数量超过安全上限");
    let environments = targets
        .into_iter()
        .map(|target| {
            let is_running = running.map(|distributions| {
                distributions
                    .iter()
                    .any(|distribution| distribution == &target.distribution)
            });
            json!({
                "id":target.id,
                "distribution":target.distribution,
                "user":target.user,
                "configDir":target.config_dir,
                "label":target.label,
                "enabled":target.enabled,
                "running":is_running,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({"provider":provider,"environments":environments}))
}

fn project_codex_session_status(
    thread: Uuid,
    observation: Value,
    active_turn: Option<String>,
) -> Result<Value> {
    let object = observation.as_object().context("Codex 会话状态响应无效")?;
    let observed_thread = object.get("threadId").and_then(Value::as_str);
    let thread_text = thread.to_string();
    ensure!(
        observed_thread.is_none() || observed_thread == Some(thread_text.as_str()),
        "Codex 会话状态返回了不同的会话"
    );
    Ok(json!({
        "thread": thread,
        "loaded": object.get("loaded").cloned().unwrap_or(Value::Bool(false)),
        "reason": object.get("reason").cloned().unwrap_or(Value::Null),
        "status": object.get("status").cloned().unwrap_or(Value::Null),
        "source": object.get("source").cloned().unwrap_or(Value::Null),
        "provider": object.get("provider").cloned().unwrap_or(Value::Null),
        "cwd": object.get("cwd").cloned().unwrap_or(Value::Null),
        "ownerVerified": object.get("ownerVerified").cloned().unwrap_or(Value::Null),
        "turn": active_turn
    }))
}

fn project_history_activity(activity: &Activity) -> Value {
    let mut projected = serde_json::Map::new();
    projected.insert("kind".into(), json!(activity.kind));
    projected.insert("title".into(), json!(activity.title));
    projected.insert("text".into(), json!(activity.text));
    if !activity.output.is_empty() {
        projected.insert("output".into(), json!(activity.output));
    }
    if let Some(exit_code) = activity.exit_code {
        projected.insert("exitCode".into(), json!(exit_code));
    }
    if let Some(status) = &activity.status {
        projected.insert("status".into(), json!(status));
    }
    if let Some(tool_name) = &activity.tool_name {
        projected.insert("toolName".into(), json!(tool_name));
    }
    if let Some(activity_type) = &activity.activity_type {
        projected.insert("activityType".into(), json!(activity_type));
    }
    if !activity.activity_files.is_empty() {
        projected.insert(
            "files".into(),
            json!(
                activity
                    .activity_files
                    .iter()
                    .take(128)
                    .map(|file| json!({"path":file.path,"added":file.added,"removed":file.removed}))
                    .collect::<Vec<_>>()
            ),
        );
    }
    if !activity.command_actions.is_empty() {
        projected.insert(
            "commandActions".into(),
            json!(
                activity
                    .command_actions
                    .iter()
                    .take(64)
                    .filter_map(|action| action.action_type.as_deref())
                    .map(|action_type| json!({"type":action_type}))
                    .collect::<Vec<_>>()
            ),
        );
    }
    Value::Object(projected)
}

fn project_live_session(
    thread: Uuid,
    owner: &bridge_domain::CodexOwnerIdentity,
    status: bridge_codex::live::LiveThreadStatus,
    resumed: bool,
) -> Result<Value> {
    ensure!(owner.thread.thread_id == thread, "Codex 会话归属已变化");
    Ok(json!({
        "thread":thread,
        "connected":true,
        "resumed":resumed,
        "status":status.status,
        "canSend":status.can_send,
        "source":owner.thread.source,
        "provider":owner.thread.provider,
        "cwd":owner.thread.cwd.as_str(),
        "ownerVerified":true
    }))
}

fn approval_response_failure(error: ApprovalResponseError) -> anyhow::Error {
    anyhow::anyhow!(match error {
        ApprovalResponseError::InvalidRequestId
        | ApprovalResponseError::InvalidDecision
        | ApprovalResponseError::InvalidResponse => "审批请求标识或操作无效",
        ApprovalResponseError::UnsupportedDecision => "该审批不支持所选操作",
        ApprovalResponseError::NotPending => "此审批已处理、已过期或不属于当前会话",
        ApprovalResponseError::Unavailable | ApprovalResponseError::UnknownResult => {
            "审批结果未确认；请检查 Codex 状态，不会自动重试"
        }
    })
}

fn model_settings_failure(error: ModelSettingsFailure) -> anyhow::Error {
    anyhow::anyhow!(match error {
        ModelSettingsFailure::Invalid(message)
        | ModelSettingsFailure::Conflict(message)
        | ModelSettingsFailure::Unavailable(message)
        | ModelSettingsFailure::Unknown(message) => message,
    })
}

fn notification_error(error: notifications::NotificationError) -> anyhow::Error {
    if let Some(field) = error.field_name() {
        anyhow::anyhow!("{field}: {}", error.message())
    } else {
        anyhow::anyhow!(error.message().to_owned())
    }
}

fn notification_snapshot_value(data_dir: &Path) -> Result<Value> {
    let config = settings(data_dir).map_err(notification_error)?;
    let mut visible = Map::new();
    for key in [
        "enabled",
        "server",
        "topic",
        "barkEnabled",
        "barkServer",
        "pushplusEnabled",
        "webhookEnabled",
        "clickBase",
        "includeTitle",
        "includeAnswer",
        "addressEnabled",
        "addressName",
        "securityEnabled",
    ] {
        if let Some(value) = config.get(key) {
            visible.insert(key.into(), value.clone());
        }
    }
    visible.insert("mobileEnabled".into(), Value::Bool(false));
    visible.insert("mobileAppLinks".into(), Value::Bool(false));
    visible.insert(
        "hasToken".into(),
        Value::Bool(
            config
                .get("token")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty()),
        ),
    );
    visible.insert(
        "hasBarkKey".into(),
        Value::Bool(
            config
                .get("barkKey")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty()),
        ),
    );
    visible.insert(
        "hasPushplusToken".into(),
        Value::Bool(
            config
                .get("pushplusToken")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty()),
        ),
    );
    if let Value::Object(webhook) = visible_webhook(&config) {
        visible.extend(webhook);
    }
    let enabled = |key: &str| config.get(key).and_then(Value::as_bool).unwrap_or(false);
    let configured = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    };
    visible.insert(
        "notificationStatus".into(),
        json!({
            "ntfy":{"enabled":enabled("enabled"),"configured":configured("topic"),"failed":false},
            "bark":{"enabled":enabled("barkEnabled"),"configured":configured("barkKey"),"failed":false},
            "pushplus":{"enabled":enabled("pushplusEnabled"),"configured":configured("pushplusToken"),"failed":false},
            "webhook":{"enabled":enabled("webhookEnabled") || config.get("webhookEndpoints").and_then(Value::as_array).is_some_and(|rows| rows.iter().any(|row| row.get("webhookEnabled") == Some(&Value::Bool(true)))),"configured":configured("webhookUrl"),"failed":false}
        }),
    );
    Ok(Value::Object(visible))
}

fn notification_credentials(data_dir: &Path, value: Value) -> Result<Value> {
    let fields = value.as_object().context("凭据读取请求无效")?;
    ensure!(
        fields
            .keys()
            .all(|key| matches!(key.as_str(), "channel" | "webhookId")),
        "凭据读取请求包含不支持的字段"
    );
    let config = settings(data_dir).map_err(notification_error)?;
    let channel = match fields.get("channel") {
        Some(channel) => Some(channel.as_str().context("凭据读取通道无效")?),
        None => None,
    };
    ensure!(
        channel == Some("webhook") || !fields.contains_key("webhookId"),
        "凭据读取请求无效"
    );
    match channel {
        None => Ok(json!({
            "token":config.get("token").and_then(Value::as_str).unwrap_or_default(),
            "barkKey":config.get("barkKey").and_then(Value::as_str).unwrap_or_default(),
            "pushplusToken":config.get("pushplusToken").and_then(Value::as_str).unwrap_or_default()
        })),
        Some("ntfy") => {
            Ok(json!({"token":config.get("token").and_then(Value::as_str).unwrap_or_default()}))
        }
        Some("bark") => {
            Ok(json!({"barkKey":config.get("barkKey").and_then(Value::as_str).unwrap_or_default()}))
        }
        Some("pushplus") => Ok(
            json!({"pushplusToken":config.get("pushplusToken").and_then(Value::as_str).unwrap_or_default()}),
        ),
        Some("webhook") => {
            let id = match fields.get("webhookId") {
                Some(id) => id.as_str().context("Webhook 标识无效")?,
                None => "legacy",
            };
            let endpoint = webhook_config(&config, id).map_err(notification_error)?;
            Ok(
                json!({"webhookUrl":endpoint.get("webhookUrl").and_then(Value::as_str).unwrap_or_default()}),
            )
        }
        Some(_) => bail!("不支持的凭据类型"),
    }
}

fn notification_watches(value: Value) -> Result<Value> {
    let fields = value.as_object().context("通知监控请求无效")?;
    ensure!(
        fields.keys().all(|key| matches!(
            key.as_str(),
            "action" | "dataDir" | "id" | "host" | "notifyOnCompletion"
        )),
        "通知监控请求包含不支持的字段"
    );
    if value.get("action").and_then(Value::as_str) == Some("list") {
        return Ok(json!({"watches":[]}));
    }
    bail!("聊天提醒由 Linux bridge-cli Gateway 提供")
}

fn save(profiles: &ClientProfiles, value: Value) -> Result<()> {
    let directory = &profiles.directory;
    let preferences = &value["preferences"];
    let auth = &value["auth"];
    ensure!(auth["mode"] == "password", "预览版要求密码登录");
    ensure!(
        preferences["codexBin"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "自定义原生连接尚不可用"
    );
    if let Some(notifications_value) = value.get("notifications") {
        let notifications = notifications_value
            .as_object()
            .context("通知配置格式不正确")?;
        ensure!(
            notifications.get("mobileEnabled") != Some(&Value::Bool(true))
                && notifications.get("mobileAppLinks") != Some(&Value::Bool(true)),
            "移动通知由 Linux bridge-cli Gateway 提供"
        );
    }
    let home = PathBuf::from(
        preferences["codexHome"]
            .as_str()
            .context("请指定 Codex 数据目录")?,
    );
    let password = auth["password"].as_str().unwrap_or_default();
    let mut profile = if directory.configured() {
        let mut previous = directory.read()?;
        if !password.is_empty() {
            previous.set_password(password)?;
        }
        previous
    } else {
        let mut first = Profile::new(home.clone(), 8787, password)?;
        first.language = directory.desktop_language()?;
        first
    };
    profile.codex_home = home;
    profile.username = auth["username"].as_str().context("用户名无效")?.into();
    profile.session_hours = serde_json::from_value(auth["sessionHours"].clone())?;
    if let Some(enabled) = preferences.get("autoStart") {
        profile.auto_start = enabled.as_bool().context("自动启动设置无效")?;
    }
    if let Some(port) = preferences.get("port") {
        profile.port = serde_json::from_value(port.clone())?;
    }
    directory.save_checked_then(
        &profile,
        || {
            #[cfg(windows)]
            {
                let previous = if directory.configured() {
                    directory.read()?.codex_home
                } else {
                    profiles.default_home.clone()
                };
                if previous != profile.codex_home {
                    profiles.check_codex_detach("desktop", &previous)?;
                }
            }
            crate::client_profiles::check_default_home(
                directory,
                profiles.legacy.as_deref(),
                &profile.codex_home,
            )
        },
        || {
            if let Some(patch) = value.get("notifications") {
                save_settings(directory.root(), patch).map_err(notification_error)?;
            }
            Ok(())
        },
    )
}

fn codex_entry_toggle(value: &Value) -> Result<bool> {
    let fields = value.as_object().context("客户端操作无效")?;
    ensure!(
        fields.keys().all(|key| matches!(
            key.as_str(),
            "action" | "provider" | "enabled" | "quitDesktop"
        )),
        "客户端开关请求包含不支持的字段"
    );
    ensure!(
        value["action"] == "toggle-client" && value["provider"] == "codex",
        "Rust 预览版仅支持管理本机 Codex 入口"
    );
    ensure!(
        value
            .get("quitDesktop")
            .is_none_or(|quit| quit.as_bool() == Some(false)),
        "Rust 网关不会退出本机 Codex 应用"
    );
    value["enabled"].as_bool().context("客户端开关状态无效")
}

fn create_intent_fingerprint(request_id: Uuid, home: &Path) -> Result<[u8; 32]> {
    let payload = serde_json::to_vec(&(request_id, home.to_string_lossy().as_ref()))?;
    Ok(Sha256::digest(payload).into())
}

fn create_runtime_fingerprint(runtime: &bridge_domain::RuntimeOwnerIdentity) -> Result<[u8; 32]> {
    runtime.validate()?;
    Ok(Sha256::digest(serde_json::to_vec(runtime)?).into())
}

fn claude_create_intent_fingerprint(
    target: &bridge_providers::ClaudeCreateTarget,
    text: &str,
) -> Result<[u8; 32]> {
    let payload = serde_json::to_vec(&(
        target.profile_identity.as_str(),
        target.cwd.to_string_lossy().as_ref(),
        target.cwd_identity.as_str(),
        text,
    ))?;
    Ok(Sha256::digest(payload).into())
}

fn claude_create_runtime_fingerprint(
    target: &bridge_providers::ClaudeCreateTarget,
) -> Result<[u8; 32]> {
    let payload = serde_json::to_vec(&(
        target.profile_dir.to_string_lossy().as_ref(),
        target.profile_identity.as_str(),
        target.executable.to_string_lossy().as_ref(),
        target.executable_identity.as_str(),
        target.cwd.to_string_lossy().as_ref(),
        target.cwd_identity.as_str(),
    ))?;
    Ok(Sha256::digest(payload).into())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AccountDetailsSection {
    Models,
    Usage,
}

fn valid_account_entry(value: &Value) -> bool {
    value == "desktop"
        || value
            .as_str()
            .and_then(|id| id.strip_prefix("codex:"))
            .is_some_and(|suffix| {
                suffix.len() == 32
                    && suffix
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
}

fn parse_read_only_account_details_request(
    value: Value,
) -> Result<(String, AccountDetailsSection, bool)> {
    let fields = value.as_object().context("账号详情请求无效")?;
    ensure!(
        fields.keys().all(|key| matches!(
            key.as_str(),
            "entry" | "action" | "id" | "section" | "refresh"
        )),
        "账号详情请求包含不支持的字段"
    );
    ensure!(
        valid_account_entry(&value["entry"]) && value["action"] == "details",
        "账号详情请求无效"
    );
    let section = match value.get("section").and_then(Value::as_str) {
        Some("models") => AccountDetailsSection::Models,
        Some("usage") => AccountDetailsSection::Usage,
        _ => bail!("账号详情区域不受支持"),
    };
    ensure!(
        value
            .get("refresh")
            .is_none_or(|refresh| refresh.as_bool().is_some()),
        "账号详情刷新参数无效"
    );
    let id = value["id"].as_str().context("账号身份已变化，请刷新列表")?;
    ensure!(valid_read_only_account_id(id), "账号身份已变化，请刷新列表");
    Ok((
        id.to_owned(),
        section,
        value
            .get("refresh")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    ))
}

fn desktop_external_url(target: &str, language: &str) -> Option<String> {
    let fixed = match target {
        "releases" => "https://github.com/try2love/codex-mobile-bridge/releases",
        "project-home" => "https://github.com/try2love/codex-mobile-bridge",
        "project-issues" => "https://github.com/try2love/codex-mobile-bridge/issues",
        "project-pulls" => "https://github.com/try2love/codex-mobile-bridge/pulls",
        "cloud-server-source" => "https://github.com/mc373906408/codex-mobile-bridge-server",
        "tailscale-download" => "https://tailscale.com/download",
        "tailscale-help" => "https://tailscale.com/docs/how-to/quickstart",
        "cloudflare-dashboard" => "https://one.dash.cloudflare.com/",
        "cloudflare-domain-help" => {
            "https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/"
        }
        "server-https-help" => "https://caddyserver.com/docs/running",
        "server-ssh-help" => "https://man.openbsd.org/sshd_config#AllowTcpForwarding",
        "cloudflare-help" => {
            "https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/downloads/"
        }
        "ntfy-help" => "https://docs.ntfy.sh/subscribe/phone/",
        "bark-help" => "https://bark.day.app/#/tutorial",
        "pushplus-home" => "https://www.pushplus.plus/uc-profile.html",
        "pushplus-verify" => "https://www.pushplus.plus/center/real-auth?source=push",
        "pushplus-limits" => "https://www.pushplus.plus/doc/guide/use.html",
        _ => {
            let section = target.strip_prefix("setup-")?;
            if !matches!(
                section,
                "lan" | "quick" | "cloudflare" | "server" | "nas" | "external" | "tailscale"
            ) {
                return None;
            }
            let language = if language == "en" { "en" } else { "zh" };
            return Some(format!(
                "https://try2love.github.io/codex-mobile-bridge/setup.html?lang={language}#{section}"
            ));
        }
    };
    Some(fixed.to_owned())
}

fn parse_codex_account_switch_id(value: Value) -> Result<String> {
    let fields = value.as_object().context("账号切换预检请求无效")?;
    ensure!(
        fields.len() == 1 && fields.contains_key("id"),
        "账号切换预检请求包含不支持的字段"
    );
    let id = fields
        .get("id")
        .and_then(Value::as_str)
        .context("账号切换预检账号标识无效")?;
    ensure!(valid_legacy_account_id(id), "账号切换预检账号标识无效");
    Ok(id.to_owned())
}

fn valid_legacy_account_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn codex_account_switch_profile_rejection(profile: &CodexProfileSnapshot) -> Option<&'static str> {
    crate::account_switch_admission::profile_rejection(profile).map(|reason| reason.reason_code())
}

fn codex_account_switch_identity_rejection(
    identity: &CodexIdentitySnapshot,
) -> Option<&'static str> {
    crate::account_switch_admission::identity_rejection(identity).map(|reason| reason.reason_code())
}

fn safe_profile_label(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= 200
        && !value
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\' | ':'))
        && !matches!(value, "." | "..")
}

#[allow(clippy::too_many_arguments)]
#[derive(Clone, Copy)]
struct CodexAccountSwitchTarget<'a> {
    kind: Option<&'a str>,
    credential_state: Option<&'a str>,
    access_management: Option<&'a str>,
}

#[derive(Clone, Copy)]
struct CodexAccountSwitchRuntime<'a> {
    owner_verified: bool,
    loaded_threads: usize,
    profile: Option<&'a CodexProfileSnapshot>,
}

fn codex_account_switch_target<'a>(
    kind: Option<&'a str>,
    credential_state: Option<&'a str>,
) -> CodexAccountSwitchTarget<'a> {
    CodexAccountSwitchTarget {
        kind,
        credential_state,
        access_management: None,
    }
}

fn codex_account_switch_target_for_state<'a>(
    row: &'a LegacyAccountRow,
    credential_state: Option<&'a str>,
) -> CodexAccountSwitchTarget<'a> {
    CodexAccountSwitchTarget {
        kind: Some(row.kind.as_str()),
        credential_state,
        access_management: Some(match row.access_management {
            LegacyAccountManagement::Auto => "auto",
            LegacyAccountManagement::External => "external",
            LegacyAccountManagement::Unknown => "unknown",
        }),
    }
}

fn codex_account_switch_runtime<'a>(
    owner_verified: bool,
    loaded_threads: usize,
    profile: Option<&'a CodexProfileSnapshot>,
) -> CodexAccountSwitchRuntime<'a> {
    CodexAccountSwitchRuntime {
        owner_verified,
        loaded_threads,
        profile,
    }
}

fn codex_account_switch_preflight_projection(
    id: &str,
    status: &str,
    eligible: bool,
    target: CodexAccountSwitchTarget<'_>,
    runtime: CodexAccountSwitchRuntime<'_>,
    reason: &str,
) -> Value {
    debug_assert!(matches!(status, "ready" | "blocked" | "unknown"));
    debug_assert!(valid_legacy_account_id(id));
    let profile = runtime.profile.map_or_else(
        || json!({"profile":null,"provider":null,"modelSource":null}),
        |profile| {
            json!({
                "profile":profile.profile.as_deref().filter(|name| safe_profile_label(name)),
                "provider":profile.provider,
                "modelSource":profile.model_source
            })
        },
    );
    json!({
        "status":status,
        "eligible":eligible,
        "readOnly":true,
        "canSwitch":false,
        "target":{
            "id":id,
            "kind":target.kind.unwrap_or("unknown"),
            "credentialState":target.credential_state.unwrap_or("unavailable"),
            "accessManagement":target.access_management.unwrap_or("unknown")
        },
        "ownerVerified":runtime.owner_verified,
        "idle":{"loadedThreads":runtime.loaded_threads},
        "profile":profile,
        "reason":reason
    })
}

fn append_legacy_account_rows(
    snapshot: &mut Value,
    credential_states: &HashMap<String, LegacyCredentialState>,
    rows: Vec<LegacyAccountRow>,
) -> Result<()> {
    let accounts = snapshot
        .get_mut("accounts")
        .and_then(Value::as_array_mut)
        .context("账号快照缺少账号列表")?;
    for row in rows {
        let credential_state = match credential_states.get(&row.id) {
            Some(LegacyCredentialState::Verified) => "verified",
            Some(LegacyCredentialState::Unavailable) | None => "unavailable",
        };
        let mut projected = serde_json::to_value(row)?;
        projected["credentialState"] = json!(credential_state);
        accounts.push(projected);
    }
    Ok(())
}

#[tauri::command]
async fn client_install_snapshot(
    window: tauri::WebviewWindow,
    console: tauri::State<'_, Console>,
) -> Result<bridge_platform::ClientInstallSnapshot, String> {
    if window.label() != "main" {
        return Err("仅允许本地控制台".into());
    }
    console
        .lifecycle
        .run(async {
            tokio::task::spawn_blocking(bridge_platform::client_install_snapshot)
                .await?
                .map_err(anyhow::Error::from)
        })
        .await
        .map_err(|error| error.to_string())
}

fn native_theme(theme: DesktopTheme) -> Option<tauri::Theme> {
    match theme {
        DesktopTheme::Dark => Some(tauri::Theme::Dark),
        DesktopTheme::Light => Some(tauri::Theme::Light),
        DesktopTheme::System => None,
    }
}

fn desktop_appearance(
    directory: &Directory,
    value: Value,
    mut apply: impl FnMut(Option<tauri::Theme>) -> Result<()>,
) -> Result<Value> {
    let previous = directory.desktop_theme();
    if value.is_null() {
        return Ok(json!({"theme": previous}));
    }
    let theme = serde_json::from_value::<DesktopTheme>(value).context("主题设置无效")?;
    apply(native_theme(theme))?;
    if let Err(error) = directory.save_desktop_theme(theme) {
        apply(native_theme(previous)).context("保存主题失败，无法恢复窗口外观")?;
        return Err(error).context("无法保存桌面主题");
    }
    Ok(json!({"theme": theme}))
}

#[tauri::command]
async fn desktop_action(
    window: tauri::WebviewWindow,
    console: tauri::State<'_, Console>,
    action: String,
    value: Value,
    expected_data_dir: Option<PathBuf>,
) -> Result<Value, String> {
    if window.label() != "main" {
        return Err("仅允许本地控制台".into());
    }
    if expected_data_dir.is_some_and(|path| path != console.directory.root()) {
        return Err("资料目录已变化，请刷新后重试".into());
    }
    if action == "zcodeOfficialLoginStart" {
        if !value.is_null() {
            return Err("ZCode 登录启动不接受客户端参数".into());
        }
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let app = window.app_handle().clone();
            return console
                .lifecycle
                .run(console.zcode_official_login_start(app))
                .await
                .map_err(|_| "无法启动安全的 ZCode 官方登录窗口".to_owned());
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            return Err("当前平台尚未接入 Rust ZCode 官方登录".into());
        }
    }
    if action == "appearance" {
        return console
            .lifecycle
            .run(async {
                let _write = if value.is_null() {
                    None
                } else {
                    Some(console.acquire_write_gate().await)
                };
                desktop_appearance(&console.directory, value, |theme| {
                    window.set_theme(theme)?;
                    Ok(())
                })
            })
            .await
            .map_err(|error| error.to_string());
    }
    if action == "choose" {
        let kind = value
            .as_str()
            .context("路径选择类型无效")
            .map_err(|error| error.to_string())?;
        let app = window.app_handle().clone();
        let panel = &console.dsh;
        return console
            .lifecycle
            .run(async move {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                match kind {
                    "file" | "dsh-binding" => app.dialog().file().pick_file(move |path| {
                        let _ = sender.send(path);
                    }),
                    "folder" | "dsh-export" | "dsh-scan" => {
                        app.dialog().file().pick_folder(move |path| {
                            let _ = sender.send(path);
                        })
                    }
                    _ => bail!("路径选择类型无效"),
                }
                let Some(path) = receiver.await.context("原生路径选择对话框已关闭")?
                else {
                    return Ok(Value::Null);
                };
                let path = path.into_path().map_err(|error| anyhow::anyhow!(error))?;
                if kind.starts_with("dsh-") {
                    panel.select(kind, &path).await?;
                }
                Ok(json!(path.to_string_lossy()))
            })
            .await
            .map_err(|error| error.to_string());
    }
    if action == "codexRemoteInstallHelper" {
        return console
            .lifecycle
            .run(console.codex_remote_install_helper(window.app_handle(), value))
            .await
            .map_err(|error| error.to_string());
    }
    if action == "wslImportLegacyTargets" {
        return console
            .lifecycle
            .run(async {
                let review = console.review_wsl_targets(value).await?;
                let snapshot = review.snapshot();
                if snapshot["pendingCount"] == 0 {
                    return Ok(json!({"status":"unchanged","imported":0,"snapshot":snapshot}));
                }
                if !crate::confirmation::ask(
                    window.app_handle(),
                    "导入旧 WSL Codex 目标",
                    review.prompt(),
                    "导入目标",
                    "取消",
                )
                .await?
                {
                    return Ok(json!({"status":"cancelled","imported":0,"snapshot":snapshot}));
                }
                console.wsl_import_legacy_targets(review).await
            })
            .await
            .map_err(|error| error.to_string());
    }
    console
        .lifecycle
        .run(console.action(&action, value))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn zcode_login_complete(
    window: tauri::WebviewWindow,
    console: tauri::State<'_, Console>,
    flow_id: String,
    session: bridge_zcode::BrowserSession,
) -> Result<Value, String> {
    let (jwt, provider, name) = session
        .into_login()
        .map_err(|_| "ZCode 登录结果无效；请在安全登录窗口中重新登录".to_owned())?;
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    {
        let flow_id = flow_id
            .parse::<Uuid>()
            .map_err(|_| "ZCode 登录流程无效或已结束".to_owned())?;
        if flow_id.is_nil() {
            return Err("ZCode 登录流程无效或已结束".into());
        }
        return console
            .lifecycle
            .run(async {
                let _write = console.acquire_write_gate().await;
                let connected = console.zcode_relay.lock().await.is_some();
                let user_home = console.zcode_user_home()?;
                console.zcode_login.complete(LoginCompletion {
                    window: &window,
                    directory: &console.directory,
                    legacy_data_dir: console.legacy_data_dir.as_deref(),
                    user_home,
                    flow_id,
                    jwt,
                    provider,
                    name,
                    connected,
                })
            })
            .await
            .map_err(|_| "ZCode 登录结果未保存；请先刷新状态或重新开始登录".to_owned());
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = (window, console, flow_id, jwt, provider, name);
        Err("当前平台尚未接入 Rust ZCode 官方登录".into())
    }
}

impl ConsoleShutdown {
    async fn shutdown(&self) -> Result<()> {
        self.lifecycle.close().await;
        let gateway = self.gateway.lock().await.stop().await;
        #[cfg(all(windows, target_arch = "x86_64"))]
        self.claude_desktop.shutdown().await;
        #[cfg(windows)]
        let harness = self.harness_web.shutdown().await;
        if let Ok(mut app) = self.live_event_app.write() {
            *app = None;
        }
        let codex = std::mem::take(&mut *self.live_sessions.write().await);
        let claude = std::mem::take(&mut *self.claude_live_sessions.write().await);
        let mut tasks = JoinSet::new();
        for (_, live) in codex {
            tasks.spawn(async move {
                live.close().await;
                Ok::<(), anyhow::Error>(())
            });
        }
        for (_, owner) in claude {
            tasks.spawn(async move { owner.runtime.lock().await.close().await });
        }
        self.claude_remote.drain(&mut tasks).await;
        let mut failures = Vec::new();
        if let Err(error) = gateway {
            failures.push(error.to_string());
        }
        #[cfg(windows)]
        if let Err(error) = harness {
            failures.push(error.to_string());
        }
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => failures.push(error.to_string()),
                Err(error) => failures.push(error.to_string()),
            }
        }
        ensure!(
            failures.is_empty(),
            "桌面自有 CLI 清理失败：{}",
            failures.join("；")
        );
        Ok(())
    }
}

pub(crate) fn desktop_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

#[cfg(all(test, feature = "custom-protocol"))]
#[test]
fn desktop_context_embeds_the_current_adapter_and_original_shell() {
    let context = desktop_context();
    let assets = context.assets();
    let adapter = assets.get(&"desktop/adapter.js".into()).unwrap();
    assert_eq!(adapter.as_ref(), include_bytes!("../adapter.js"));
    let page = assets.get(&"desktop/index.html".into()).unwrap();
    let html = std::str::from_utf8(&page).unwrap();
    assert!(html.contains(r#"<script src="adapter.js"></script>"#));
    assert!(
        assets
            .get(&"web/features/accounts/account.css".into())
            .is_some()
    );
}

pub fn run() -> Result<()> {
    let context = desktop_context();
    // Read the identity embedded by Tauri, before opening a display or profile.
    if std::env::args_os().skip(1).eq(["--version"]) {
        ensure!(
            context.assets().get(&"desktop/index.html".into()).is_some()
                && context.assets().get(&"desktop/adapter.js".into()).is_some(),
            "桌面程序缺少内嵌的原版页面或命令适配器"
        );
        let identifier = &context.config().identifier;
        let version = &context.package_info().version;
        ensure!(
            identifier == env!("BRIDGE_PRODUCT_IDENTIFIER")
                && version.to_string() == env!("BRIDGE_PRODUCT_VERSION"),
            "桌面程序的 Tauri 产品标识或版本与打包元数据不一致"
        );
        println!("{identifier} {version}");
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    tauri::async_runtime::set(runtime.handle().clone());
    let console_shutdown = Arc::new(StdRwLock::new(None));
    let setup_shutdown = Arc::clone(&console_shutdown);
    let exit_runtime = Arc::new(StdMutex::new(Some(runtime)));
    let shutdown_started = Arc::new(AtomicBool::new(false));
    let shutdown_finished = Arc::new(AtomicBool::new(false));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            #[cfg(feature = "native-fixtures")]
            let fixture_root = std::env::var_os("CMB_DESKTOP_TEST_ROOT").map(PathBuf::from);
            #[cfg(not(feature = "native-fixtures"))]
            let fixture_root: Option<PathBuf> = None;
            if let Some(root) = &fixture_root
                && !root.is_absolute()
            {
                return Err(anyhow::anyhow!("原生测试资料目录必须是绝对路径").into());
            }
            let profile_root = fixture_root
                .as_ref()
                .map(|root| root.join("profile"))
                .unwrap_or(rust_profile_root(&app.path().local_data_dir()?));
            let default_home = fixture_root
                .as_ref()
                .map(|root| root.join("codex"))
                .unwrap_or(app.path().home_dir()?.join(".codex"));
            let directory = Directory::open(profile_root)?;
            let legacy_data_dir = if fixture_root.is_some() {
                None
            } else {
                load_legacy_profile(&directory, &app.path().config_dir()?)?
            };
            let english = directory
                .desktop_language()
                .is_ok_and(|language| language == "en");
            let mut console = Console::new(directory.clone(), default_home)?;
            console.set_remote_access(RemoteAccess::for_executable(&std::env::current_exe()?));
            console.set_legacy_data_dir(legacy_data_dir);
            console.set_live_event_app(app.handle().clone());
            *setup_shutdown
                .write()
                .map_err(|_| anyhow::anyhow!("桌面关闭状态不可用"))? =
                Some(console.shutdown_handle());
            app.manage(console);
            if directory.configured() && directory.read()?.auto_start {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let console = handle.state::<Console>();
                    if let Err(error) = console
                        .lifecycle
                        .run(console.action("start", Value::Null))
                        .await
                    {
                        eprintln!("网关自动启动失败：{error:#}");
                    }
                });
            }
            tray::install(app, english)?;
            let arguments = std::env::args_os().collect::<Vec<_>>();
            let startup = login_startup_snapshot()?;
            let installed_package = startup["supported"] == true;
            let main = app
                .get_webview_window("main")
                .context("桌面控制台窗口不可用")?;
            main.set_theme(native_theme(directory.desktop_theme()))?;
            if should_show_main_window(&arguments, installed_package) {
                main.show()?;
            }
            Ok(())
        })
        .on_window_event(tray::window_event)
        .invoke_handler(tauri::generate_handler![
            desktop_action,
            client_install_snapshot,
            zcode_login_complete
        ])
        .build(context)?;
    app.run(move |app, event| match event {
        tauri::RunEvent::ExitRequested { code, api, .. } => {
            if shutdown_finished.load(Ordering::Acquire) {
                return;
            }
            api.prevent_exit();
            if shutdown_started.swap(true, Ordering::AcqRel) {
                return;
            }
            let shutdown = match console_shutdown.read() {
                Ok(guard) => match guard.clone() {
                    Some(shutdown) => shutdown,
                    None => {
                        shutdown_started.store(false, Ordering::Release);
                        eprintln!("桌面退出处理器未初始化");
                        return;
                    }
                },
                Err(_) => {
                    shutdown_started.store(false, Ordering::Release);
                    eprintln!("桌面关闭状态不可用");
                    return;
                }
            };
            let exit_runtime = Arc::clone(&exit_runtime);
            let shutdown_finished = Arc::clone(&shutdown_finished);
            let exit_app = app.clone();
            let exit_code = code.unwrap_or_default();
            let spawned = std::thread::Builder::new()
                .name("cmb-desktop-shutdown".into())
                .spawn(move || {
                    let runtime = exit_runtime
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .take();
                    let Some(runtime) = runtime else {
                        eprintln!("桌面运行时已关闭，拒绝重复退出");
                        return;
                    };
                    if let Err(error) = runtime.block_on(shutdown.shutdown()) {
                        eprintln!("桌面自有 CLI 清理失败：{error:#}");
                    }
                    drop(runtime);
                    shutdown_finished.store(true, Ordering::Release);
                    exit_app.exit(exit_code);
                });
            if let Err(error) = spawned {
                shutdown_started.store(false, Ordering::Release);
                eprintln!("无法启动桌面退出清理线程：{error}");
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => tray::show(app),
        _ => {}
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    mod application_paths;
    #[cfg(windows)]
    mod hosted_codex;

    use super::*;
    use bridge_codex::CodexIdentityKind;
    use bridge_codex::accounts::codex_account_usage_projection;
    use bridge_domain::ModelSource;
    use rusqlite::Connection;

    #[cfg(windows)]
    mod wsl_registration;

    #[cfg(windows)]
    mod remote_creation;

    #[cfg(any(windows, target_os = "linux"))]
    #[path = "../../../../test-support/antigravity.rs"]
    mod native_fixture;

    #[cfg(any(windows, target_os = "linux"))]
    #[path = "../../../../test-support/claude_native.rs"]
    mod claude_native;

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    async fn antigravity_account_panel_reads_live_sources_without_a_conversation() -> Result<()> {
        let Some(fixture) = native_fixture::Fixture::start()? else {
            return Ok(());
        };
        let console = Console::new(
            Directory::open(fixture.home.join("profile"))?,
            fixture.home.join(".codex"),
        )?;
        std::fs::remove_file(
            fixture
                .home
                .join(".gemini/antigravity/conversation_summaries.db"),
        )?;
        let list = json!({"action":"accounts","operation":"list","provider":"antigravity","entry":"antigravity"});
        for (key, value) in [
            ("operation", "switch"),
            ("entry", "other"),
            ("home", "other"),
            ("surface", "cli"),
        ] {
            let mut invalid = list.clone();
            invalid[key] = json!(value);
            assert!(console.action("desktopSessions", invalid).await.is_err());
        }
        let server = fixture.serve(false)?;
        let accounts = console.action("desktopSessions", list.clone()).await?;
        server.join().unwrap();
        assert_eq!(accounts["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(accounts["accounts"][0]["surface"], "app");
        assert_eq!(accounts["accounts"][0]["saved"], false);
        assert_eq!(accounts["accounts"][0]["email"], "private@example.invalid");
        assert_eq!(accounts["readOnly"], true);
        assert_eq!(accounts["canSwitch"], false);
        assert!(!accounts.to_string().contains("never-export"));
        let models = json!({"action":"account","provider":"antigravity","entry":"antigravity","refresh":false});
        let status = |email: &str| {
            json!({"userStatus":{"email":email,"secret":"never-export",
            "cascadeModelConfigData":{"clientModelConfigs":[{"modelId":"fixture-model","label":"Fixture Model",
            "modelOrAlias":{"model":"MODEL_FIXTURE"},"quotaInfo":{"remainingFraction":0.5}}]}}})
        };
        let server = fixture.serve_requests(3, move |method, body| match method {
            "GetUserStatus" => status("private@example.invalid"),
            "RetrieveUserQuotaSummary" => {
                assert_eq!(body["forceRefresh"], false);
                json!({"response":{"groups":[{"displayName":"Fixture Model", "private":"never-export",
                    "buckets":[{"window":"5h","remainingFraction":0.25}]}]}})
            }
            _ => panic!("unexpected method {method}"),
        })?;
        let catalog = console.action("desktopSessions", models.clone()).await?;
        server.join().unwrap();
        assert_eq!(
            catalog["cache"]["identity"],
            accounts["modelCatalogIdentity"]
        );
        assert_eq!(
            catalog["groups"][0]["models"][0]["quotaWindows"][0]["remainingPercent"],
            25.0
        );
        assert_eq!(catalog["groups"][0]["usageSummary"]["status"], "ready");
        assert_eq!(catalog["groups"][1]["models"], json!([]));
        assert!(!catalog.to_string().contains("private@"));
        assert!(!catalog.to_string().contains("never-export"));
        let server = fixture.serve(false)?;
        let cached = console.action("desktopSessions", models.clone()).await?;
        server.join().unwrap();
        assert_eq!(
            catalog["groups"][0]["usageSummary"]["groups"],
            cached["groups"][0]["usageSummary"]["groups"]
        );
        let mut refresh = models.clone();
        refresh["refresh"] = json!(true);
        for change in [false, true] {
            let mut queried = false;
            let server = fixture.serve_requests(3, move |method, body| match method {
                "GetUserStatus" if queried && change => status("different@example.invalid"),
                "GetUserStatus" => status("private@example.invalid"),
                "RetrieveUserQuotaSummary" => {
                    assert_eq!(body["forceRefresh"], true);
                    queried = true;
                    json!({"error":"unsupported"})
                }
                _ => panic!("unexpected method {method}"),
            })?;
            let result = console.action("desktopSessions", refresh.clone()).await?;
            server.join().unwrap();
            if change {
                assert_ne!(
                    result["cache"]["identity"],
                    accounts["modelCatalogIdentity"]
                );
                assert_eq!(result["groups"][0]["models"], json!([]));
                assert!(!result.to_string().contains("remainingPercent"));
            } else {
                assert_eq!(result["groups"][0]["usageSummary"]["status"], "stale");
                assert_eq!(
                    result["groups"][0]["usageSummary"]["checkedAt"],
                    catalog["groups"][0]["usageSummary"]["checkedAt"]
                );
            }
        }
        let server = fixture.serve(true)?;
        let rotated = console.action("desktopSessions", list).await?;
        server.join().unwrap();
        assert_eq!(rotated["accounts"], json!([]));
        assert_eq!(rotated["capabilities"]["models"], false);
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    async fn antigravity_native_catalog_uses_exact_surface_and_rechecks_after_read() -> Result<()> {
        let Some(fixture) = native_fixture::Fixture::start()? else {
            return Ok(());
        };
        let console = Console::new(
            Directory::open(fixture.home.join("profile"))?,
            fixture.home.join(".codex"),
        )?;
        let list = console
            .action(
                "desktopSessions",
                json!({"action":"antigravity-management","operation":"list"}),
            )
            .await?;
        assert_eq!(list["surfaces"][0]["connected"], true);
        assert_eq!(list["readOnly"], true);
        let request = json!({"action":"antigravity-management","operation":"catalog","surface":"app","sessionId":fixture.id,"refresh":true});
        for (field, value) in [
            ("surface", "cli"),
            ("operation", "settings"),
            ("entry", "other"),
            ("sessionId", "12345678-1234-4234-9234-123456789012"),
        ] {
            let mut invalid = request.clone();
            invalid[field] = json!(value);
            assert!(console.action("desktopSessions", invalid).await.is_err());
        }
        let server = fixture.serve(false)?;
        let catalog = console.action("desktopSessions", request.clone()).await?;
        native_fixture::check_catalog(&catalog);
        server.join().unwrap();
        assert_eq!(catalog["capabilities"]["localModelSettings"], true);
        let settings = json!({"action":"antigravity-management","operation":"settings","id":Uuid::new_v4(),
            "surface":"app","sessionId":fixture.id,"model":"fixture-model","modelCatalogIdentity":catalog["cache"]["identity"]});
        for (field, value) in [
            ("model", "MODEL_FORGED"),
            ("modelCatalogIdentity", "stale"),
            ("effort", "high"),
        ] {
            let mut invalid = settings.clone();
            invalid[field] = json!(value);
            let server = fixture.serve(false)?;
            assert!(console.action("desktopSessions", invalid).await.is_err());
            server.join().unwrap();
        }
        let server = fixture.serve(false)?;
        assert_eq!(
            console.action("desktopSessions", settings.clone()).await?["status"],
            "accepted"
        );
        server.join().unwrap();
        let server = fixture.serve(false)?;
        let saved = console.action("desktopSessions", request.clone()).await?;
        assert_eq!(saved["currentModel"], "fixture-model");
        server.join().unwrap();
        let server = fixture.serve(true)?;
        assert!(console.action("desktopSessions", request).await.is_err());
        server.join().unwrap();
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn legacy_wsl_import_binds_both_registries_to_the_native_review() -> Result<()> {
        use std::fs;
        let tmp = tempfile::tempdir()?;
        let legacy = tmp.path().join("legacy");
        fs::create_dir_all(legacy.join("codex-entries"))?;
        let path = legacy.join("codex-entries/entries.json");
        let source = |distribution: &str| -> Result<Vec<u8>> {
            let id = bridge_storage::wsl_target_id(distribution, "alice", "/home/alice/.codex")?;
            Ok(serde_json::to_vec(&json!({"version":1,"entries":[{
                "id":id,"distribution":distribution,"user":"alice","home":"/home/alice/.codex",
                "label":"dev","enabled":true
            }]}))?)
        };
        let original = source("Debian")?;
        fs::write(&path, &original)?;
        let directory = Directory::open(tmp.path().join("rust"))?;
        let mut console = Console::new(directory.clone(), tmp.path().join("codex"))?;
        console.legacy_data_dir = Some(legacy);
        assert!(
            console
                .action("wslImportLegacyTargets", Value::Null)
                .await
                .is_err()
        );
        assert!(
            console
                .review_wsl_targets(json!({"confirmed":true}))
                .await
                .is_err()
        );
        let review = console.review_wsl_targets(Value::Null).await?;
        assert_eq!(review.snapshot()["pendingCount"], 1);
        assert!(review.prompt().contains("alice@Debian"));
        assert!(!review.snapshot().to_string().contains("/home/alice"));
        fs::write(&path, source("Ubuntu")?)?;
        assert!(console.wsl_import_legacy_targets(review).await.is_err());
        assert!(WslTargetRegistry::open(&directory)?.list()?.is_empty());
        fs::write(&path, &original)?;
        let review = console.review_wsl_targets(Value::Null).await?;
        WslTargetRegistry::open(&directory)?.register(
            "Ubuntu",
            "bob",
            "/home/bob/.codex",
            "other",
        )?;
        assert!(console.wsl_import_legacy_targets(review).await.is_err());
        let review = console.review_wsl_targets(Value::Null).await?;
        let result = console.wsl_import_legacy_targets(review).await?;
        assert_eq!(result["imported"], 1);
        assert_eq!(result["snapshot"]["pendingCount"], 0);
        assert_eq!(fs::read(path)?, original);
        Ok(())
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) mod windows_provider_catalogs;

    pub(super) async fn serve_models(
        body: &'static str,
    ) -> Result<(String, tokio::sync::mpsc::UnboundedReceiver<String>)> {
        serve_models_with(body, || {}).await
    }

    pub(super) async fn serve_models_with(
        body: &'static str,
        before_reply: impl Fn() + Send + 'static,
    ) -> Result<(String, tokio::sync::mpsc::UnboundedReceiver<String>)> {
        serve_http_fixture(move |_| {
            before_reply();
            ("application/json", body)
        })
        .await
    }

    pub(super) async fn serve_http_fixture(
        respond: impl Fn(&str) -> (&'static str, &'static str) + Send + 'static,
    ) -> Result<(String, tokio::sync::mpsc::UnboundedReceiver<String>)> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let url = format!("http://{}", listener.local_addr()?);
        let (sender, requests) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut reader = BufReader::new(&mut stream);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    let remaining = 8192 - headers.len();
                    if !matches!((&mut reader).take(remaining as u64).read_line(&mut headers).await, Ok(n) if n > 0)
                    {
                        return;
                    }
                }
                let length = headers
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .map_or(0, |(_, value)| {
                        value.trim().parse::<u64>().unwrap_or(u64::MAX)
                    });
                if length > 4 * 1024 * 1024
                    || tokio::io::copy(&mut reader.take(length), &mut tokio::io::sink())
                        .await
                        .ok()
                        != Some(length)
                {
                    return;
                }
                let (content_type, body) = respond(&headers);
                if sender.send(headers).is_err() {
                    return;
                }
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        Ok((url, requests))
    }

    fn codex_account_list_snapshot(identity: Value) -> Result<Value> {
        bridge_codex::accounts::readonly_accounts_snapshot(&serde_json::from_value(identity)?)
    }

    fn create_codex_history_fixture(home: &std::path::Path, thread: Uuid) -> Result<()> {
        let session_dir = home.join("sessions/2026/12/22");
        std::fs::create_dir_all(&session_dir)?;
        let rollout = session_dir.join(format!("{thread}.jsonl"));
        let codex = home.join("project");
        std::fs::create_dir_all(&codex)?;
        let records = [
            json!({"type":"session_meta","payload":{"id":thread}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-1","thread_id":thread}}),
            json!({"type":"response_item","payload":{"type":"message","id":"user-1","role":"user","content":[{"type":"input_text","text":"Question"}]}}),
            json!({"type":"response_item","payload":{"type":"message","id":"assistant-1","role":"assistant","content":[{"type":"output_text","text":"Answer"}]}}),
        ];
        let mut contents = String::new();
        for record in records {
            contents.push_str(&serde_json::to_string(&record)?);
            contents.push('\n');
        }
        std::fs::write(&rollout, contents)?;

        let database = Connection::open(home.join("state_1.sqlite"))?;
        database.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                cwd TEXT NOT NULL,
                archived INTEGER NOT NULL,
                rollout_path TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                title TEXT NOT NULL,
                source TEXT NOT NULL,
                model_provider TEXT NOT NULL
            );",
        )?;
        database.execute(
            "INSERT INTO threads (id,cwd,archived,rollout_path,updated_at,title,source,model_provider)
             VALUES (?1,?2,0,?3,1,'Local thread','cli','openai')",
            rusqlite::params![
                thread.to_string(),
                codex.to_string_lossy().to_string(),
                rollout.to_string_lossy().to_string()
            ],
        )?;
        drop(database);
        Ok(())
    }

    fn create_codex_session_fixture(home: &std::path::Path) -> Result<Vec<Uuid>> {
        std::fs::create_dir_all(home)?;
        let database = Connection::open(home.join("state_1.sqlite"))?;
        database.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                cwd TEXT NOT NULL,
                archived INTEGER NOT NULL,
                rollout_path TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                title TEXT NOT NULL,
                source TEXT NOT NULL
            );",
        )?;
        let mut ids = Vec::new();
        for index in 0..22 {
            let thread = Uuid::new_v4();
            ids.push(thread);
            database.execute(
                "INSERT INTO threads (id,cwd,archived,rollout_path,updated_at,title,source)
                 VALUES (?1,?2,0,'unused.jsonl',?3,?4,'vscode')",
                rusqlite::params![
                    thread.to_string(),
                    home.join(format!("project-{index:02}"))
                        .to_string_lossy()
                        .to_string(),
                    100 - index,
                    format!("Search session {index:02}")
                ],
            )?;
        }
        let workspace_thread = Uuid::new_v4();
        database.execute(
            "INSERT INTO threads (id,cwd,archived,rollout_path,updated_at,title,source)
             VALUES (?1,?2,0,'unused.jsonl',200,'Workspace title','cli')",
            rusqlite::params![
                workspace_thread.to_string(),
                home.join("unique-workspace").to_string_lossy().to_string()
            ],
        )?;
        let archived_thread = Uuid::new_v4();
        database.execute(
            "INSERT INTO threads (id,cwd,archived,rollout_path,updated_at,title,source)
             VALUES (?1,?2,1,'unused.jsonl',300,'Search archived','vscode')",
            rusqlite::params![
                archived_thread.to_string(),
                home.join("archived-project").to_string_lossy().to_string()
            ],
        )?;
        Ok(ids)
    }

    #[test]
    fn desktop_appearance_reads_applies_and_rolls_back_when_saving_fails() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let query =
            || desktop_appearance(&directory, Value::Null, |_| panic!("read applied a theme"));
        assert_eq!(query()?, json!({"theme":"system"}));
        let mut applied = Vec::new();
        let mut set = |value| {
            desktop_appearance(&directory, value, |theme| {
                applied.push(theme);
                Ok(())
            })
        };
        assert!(set(json!({"theme":"dark"})).is_err());
        assert_eq!(set(json!("dark"))?, json!({"theme":"dark"}));
        let guard = directory.lock()?;
        assert!(set(json!("light")).is_err());
        drop(guard);
        assert_eq!(query()?, json!({"theme":"dark"}));
        assert!(
            desktop_appearance(&directory, json!("light"), |_| bail!("native failure")).is_err()
        );
        assert_eq!(query()?, json!({"theme":"dark"}));
        assert_eq!(set(json!("system"))?, json!({"theme":"system"}));
        assert_eq!(
            applied,
            [
                Some(tauri::Theme::Dark),
                Some(tauri::Theme::Light),
                Some(tauri::Theme::Dark),
                None
            ]
        );
        Ok(())
    }

    #[test]
    fn login_startup_support_requires_the_complete_installed_payload() -> Result<()> {
        let root = tempfile::tempdir()?;
        let executable = root.path().join("Codex Mobile Bridge.exe");
        std::fs::write(&executable, b"fixture")?;
        assert!(!package_supports_login_startup(&executable));
        for name in ["LICENSE", "NOTICE", "README.md"] {
            std::fs::write(root.path().join(name), b"fixture")?;
        }
        assert!(package_supports_login_startup(&executable));
        assert!(!package_supports_login_startup(
            &root.path().join("bridge-desktop.exe")
        ));
        Ok(())
    }

    #[test]
    fn login_startup_argument_hides_only_an_installed_package() {
        let ordinary = vec![OsString::from("Codex Mobile Bridge.exe")];
        let startup = vec![
            OsString::from("Codex Mobile Bridge.exe"),
            OsString::from(LOGIN_STARTUP_ARGUMENT),
        ];
        assert!(should_show_main_window(&ordinary, true));
        assert!(should_show_main_window(&startup, false));
        assert!(!should_show_main_window(&startup, true));
    }

    #[test]
    fn login_startup_save_field_is_boolean_and_removed_before_profile_save() -> Result<()> {
        let mut request = json!({"loginStartup":true,"preferences":{"autoStart":false}});
        assert_eq!(take_login_startup_setting(&mut request)?, Some(true));
        assert!(request.get("loginStartup").is_none());
        assert_eq!(request["preferences"]["autoStart"], false);

        let mut invalid = json!({"loginStartup":"yes"});
        assert!(take_login_startup_setting(&mut invalid).is_err());
        Ok(())
    }

    #[test]
    fn legacy_desktop_location_imports_only_the_supported_profile() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config_dir = root.path().join("config");
        let legacy = root.path().join("legacy");
        let codex_home = root.path().join("codex");
        std::fs::create_dir_all(&legacy)?;
        std::fs::create_dir_all(&codex_home)?;
        let legacy_profile = Profile::new(codex_home.clone(), 8899, "a-long-legacy-password")?;
        let mut auth = serde_json::to_value(&legacy_profile)?;
        auth["mode"] = json!("password");
        auth["algorithm"] = json!("pbkdf2-sha256");
        auth["iterations"] = json!(600_000);
        let auth = auth
            .as_object_mut()
            .context("serialized profile must be an object")?;
        let config = json!({"auth":auth,"origins":[],"connections":[]});
        let desktop = json!({"codexHome":codex_home,"port":8899,"lan":true,
            "lanInterfaces":["192.168.1.8"],"autoStart":true});
        std::fs::write(legacy.join("config.json"), serde_json::to_vec(&config)?)?;
        std::fs::write(legacy.join("desktop.json"), serde_json::to_vec(&desktop)?)?;
        std::fs::write(legacy.join("ui-language.json"), br#"{"language":"en"}"#)?;
        std::fs::write(legacy.join("accounts"), "private-account-data")?;
        let location = config_dir.join("codex-mobile-bridge-desktop");
        std::fs::create_dir_all(&location)?;
        std::fs::write(
            location.join("bridge-location.json"),
            serde_json::to_vec(&json!({"dataDir":legacy}))?,
        )?;
        let directory = Directory::open(root.path().join("rust"))?;

        let resolved = load_legacy_profile(&directory, &config_dir)?;
        assert_eq!(resolved, Some(legacy.canonicalize()?));
        let migrated = directory.read()?;
        assert_eq!(migrated.codex_home, codex_home);
        assert_eq!(migrated.port, 8899);
        assert!(migrated.lan);
        assert_eq!(migrated.lan_interfaces, Some(vec!["192.168.1.8".parse()?]));
        assert_eq!(migrated.language, "en");
        assert!(!migrated.auto_start);
        assert!(migrated.verify("admin", "a-long-legacy-password"));
        assert!(legacy.join("accounts").is_file());
        assert!(!directory.root().join("accounts").exists());
        assert!(directory.root().join("legacy-migration.json").is_file());
        std::fs::write(
            legacy.join("desktop-appearance.json"),
            br#"{"theme":"dark"}"#,
        )?;
        assert_eq!(load_legacy_profile(&directory, &config_dir)?, resolved);
        assert_eq!(directory.desktop_theme(), DesktopTheme::Dark);
        directory.save_desktop_theme(DesktopTheme::System)?;
        std::fs::write(
            legacy.join("desktop.json"),
            b"invalid after first migration",
        )?;
        assert_eq!(load_legacy_profile(&directory, &config_dir)?, resolved);
        assert_eq!(directory.read()?.port, 8899);
        assert_eq!(directory.desktop_theme(), DesktopTheme::System);
        std::fs::write(location.join("bridge-location.json"), b"invalid")?;
        assert_eq!(load_legacy_profile(&directory, &config_dir)?, None);
        assert_eq!(directory.read()?.port, 8899);
        Ok(())
    }

    #[tokio::test]
    async fn desktop_updates_expose_downloads_without_installation_or_a_gateway() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let snapshot = console.snapshot().await?;
        let package: Value = serde_json::from_str(include_str!("../../../package.json"))?;
        let product_version = package["version"]
            .as_str()
            .context("package.json product version is missing")?;
        assert_eq!(env!("BRIDGE_PRODUCT_VERSION"), product_version);
        assert_eq!(snapshot["update"]["supported"], true);
        assert_eq!(snapshot["update"]["current"], product_version);
        assert_eq!(
            snapshot["update"]["channel"],
            if product_version.contains('-') {
                "preview"
            } else {
                "stable"
            }
        );
        assert_eq!(snapshot["update"]["state"], "idle");
        assert_eq!(snapshot["update"]["canInstall"], false);
        assert_eq!(
            console
                .action("updateCache", json!({"action":"list"}))
                .await?,
            json!({"entries":[],"totalBytes":0})
        );
        assert!(!console.directory.root().join("desktop-updates").exists());
        for (name, invalid) in [
            ("installUpdate", json!({"candidateId":Uuid::new_v4()})),
            (
                "updateVersions",
                json!({"action":"list", "url":"https://example.org"}),
            ),
            ("checkUpdate", json!({"channel":"nightly"})),
            ("skipUpdate", Value::Null),
            ("downloadUpdate", json!({"candidateId":Uuid::new_v4()})),
            (
                "updateCache",
                json!({"action":"delete", "ids":["../profile.json"], "confirmed":true}),
            ),
        ] {
            assert!(console.action(name, invalid).await.is_err(), "{name}");
        }
        assert_eq!(snapshot["loginStartup"]["supported"], false);
        assert_eq!(snapshot["devicesAvailable"], false);
        Ok(())
    }

    #[tokio::test]
    async fn configured_snapshot_declares_embedded_gateway_availability() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        directory.save(&Profile::new(
            root.path().join("codex"),
            8787,
            "a-long-test-password",
        )?)?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let snapshot = console.snapshot().await?;
        assert_eq!(snapshot["desktopServiceMode"], "cli-only");
        assert_eq!(snapshot["runtime"]["running"], false);
        assert_eq!(snapshot["runtime"]["available"], true);
        assert_eq!(snapshot["urls"], json!([]));
        assert_eq!(snapshot["devicesAvailable"], false);
        Ok(())
    }

    #[tokio::test]
    async fn desktop_notification_config_is_redacted_and_mobile_gateway_only() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        save_settings(
            console.directory.root(),
            &json!({
                "topic":"rust-preview",
                "token":"ntfy-secret",
                "barkKey":"bark-secret",
                "pushplusToken":"push-secret"
            }),
        )
        .map_err(notification_error)?;
        let snapshot = console.snapshot().await?;
        assert_eq!(snapshot["notifications"]["hasToken"], true);
        assert_eq!(snapshot["notifications"]["hasBarkKey"], true);
        assert_eq!(snapshot["notifications"]["hasPushplusToken"], true);
        assert!(snapshot["notifications"].get("token").is_none());
        assert_eq!(snapshot["notifications"]["mobileEnabled"], false);

        let credentials = console.action("readCredentials", json!({})).await?;
        assert_eq!(credentials["token"], "ntfy-secret");
        assert_eq!(credentials["barkKey"], "bark-secret");
        assert_eq!(credentials["pushplusToken"], "push-secret");
        for invalid in [
            json!({"channel":null}),
            json!({"webhookId":"legacy"}),
            json!({"channel":"webhook","webhookId":false}),
        ] {
            assert!(console.action("readCredentials", invalid).await.is_err());
        }
        assert_eq!(
            console
                .action("notificationWatches", json!({"action":"list"}))
                .await?["watches"],
            json!([])
        );
        assert!(
            console
                .action(
                    "notificationWatches",
                    json!({"action":"update","id":"x","host":"local","notifyOnCompletion":true})
                )
                .await
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn notification_test_accepts_empty_ntfy_receipts_and_bounds_streamed_bodies() -> Result<()>
    {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        save_settings(
            console.directory.root(),
            &json!({
                "server":format!("http://{}", listener.local_addr()?), "topic":"test-channel"
            }),
        )
        .map_err(notification_error)?;
        let request = || console.action("testNotification", json!({"channel":"ntfy"}));
        let respond = async |response: Vec<u8>| {
            let (mut stream, _) = listener.accept().await?;
            let mut reader = BufReader::new(&mut stream);
            let mut length = 0;
            loop {
                let mut line = String::new();
                ensure!(reader.read_line(&mut line).await? > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse::<usize>()?;
                }
            }
            ensure!((1..4096).contains(&length));
            let mut payload = vec![0u8; length];
            reader.read_exact(&mut payload).await?;
            assert_eq!(
                serde_json::from_slice::<Value>(&payload)?["topic"],
                "test-channel"
            );
            stream.write_all(&response).await?;
            Ok::<_, anyhow::Error>(stream)
        };
        let (reply, stream) = tokio::join!(
            request(),
            respond(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec())
        );
        drop(stream?);
        assert_eq!(reply?["ok"], true);
        // Keep the response open past the limit. Waiting for EOF would hang until the timeout.
        let mut bytes = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10000\r\n".to_vec();
        bytes.extend(vec![b'a'; MAX_RESPONSE_BYTES]);
        bytes.extend_from_slice(b"\r\n1\r\nx\r\n");
        let (reply, stream) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(request(), respond(bytes))
        })
        .await?;
        drop(stream?);
        assert!(reply.unwrap_err().to_string().contains("响应过大"));
        Ok(())
    }

    #[tokio::test]
    async fn harness_commands_only_read_detect_and_save_stopped_configuration() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let status = console
            .action("harness", json!({"action":"status"}))
            .await?;
        assert!(matches!(
            status["state"].as_str(),
            Some("unknown" | "stopped" | "running")
        ));
        assert_eq!(
            status["config"]["home"],
            bridge_storage::HarnessConfig::defaults_for(console.directory.root()).home
        );
        let detected = console
            .action("harness", json!({"action":"detect"}))
            .await?;
        assert!(detected["detected"].is_null() || detected["detected"].is_string());
        assert_eq!(detected["logs"], json!([]));
        assert_eq!(detected["config"], status["config"]);

        let executable = root.path().join("harness.exe");
        let workspace = root.path().join("workspace");
        std::fs::write(&executable, "fixture")?;
        std::fs::create_dir_all(&workspace)?;
        #[cfg(windows)]
        {
            let saved = console
                .action(
                    "harness",
                    json!({
                        "action":"save",
                        "executable":executable,
                        "workspace":workspace,
                        "home":root.path().join("harness-home"),
                    }),
                )
                .await?;
            assert_eq!(saved["state"], "stopped");
            assert_eq!(saved["running"], false);
            let panel = console
                .action("harness", json!({"action":"save","config":saved["config"]}))
                .await?;
            assert_eq!(panel, saved);
            let script = root.path().join("dsh.js");
            std::fs::write(&script, b"fixture")?;
            let mut invalid = saved["config"].clone();
            invalid["executable"] = json!(script);
            assert!(
                console
                    .action("harness", json!({"action":"save","config":invalid}))
                    .await
                    .is_err()
            );
            assert_eq!(
                Path::new(
                    saved["config"]["executable"]
                        .as_str()
                        .context("Harness path missing")?
                )
                .canonicalize()?,
                executable.canonicalize()?
            );
            assert_eq!(
                console
                    .action("harness", json!({"action":"status"}))
                    .await?["config"],
                saved["config"]
            );
        }
        #[cfg(not(windows))]
        {
            let error = console
                .action(
                    "harness",
                    json!({
                        "action":"save",
                        "executable":executable,
                        "workspace":workspace,
                        "home":root.path().join("harness-home"),
                    }),
                )
                .await
                .expect_err("configuration writes require verified stop-state support");
            assert!(error.to_string().contains("无法核验 Harness 已停止"));
        }
        for request in [
            json!({"action":"start"}),
            json!({"action":"stop"}),
            json!({"action":"open"}),
            json!({"action":"status","home":"C:/untrusted"}),
            json!({"action":"save","config":status["config"],"executable":"other"}),
            json!({"action":"save","executable":"x","workspace":"y","home":"z","unknown":true}),
        ] {
            assert!(console.action("harness", request).await.is_err());
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn device_management_is_unavailable_without_a_desktop_gateway() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let error = console
            .action("devices", json!({"action":"usage","id":"a".repeat(64)}))
            .await
            .expect_err("desktop does not provide a gateway device API");
        assert!(error.to_string().contains("请先启动网关"));
        Ok(())
    }

    #[tokio::test]
    async fn antigravity_management_only_reads_titles_from_the_default_home() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join(".codex"))?;
        let surface = root.path().join(".gemini/antigravity");
        std::fs::create_dir_all(&surface)?;
        let db = rusqlite::Connection::open(surface.join("conversation_summaries.db"))?;
        let inventory = console
            .action("desktopSessions", json!({"action":"list"}))
            .await?;
        let row = inventory["clients"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "antigravity")
            .unwrap();
        assert_eq!(row["capabilities"]["management"], true);
        assert_eq!(row["enabled"], false);
        assert_eq!(inventory["gatewayRunning"], false);
        let list = json!({"action":"antigravity-management","operation":"list"});
        assert!(
            console
                .action("desktopSessions", list.clone())
                .await
                .is_err()
        );
        db.execute_batch("CREATE TABLE conversation_summaries(conversation_id,title,preview,last_modified_time,workspace_uris,source,step_count,nesting_depth,parent_conversation_id);
            INSERT INTO conversation_summaries VALUES ('12345678-1234-4234-9234-123456789012','本机标题','private-preview',1,'private-cwd','',1,0,NULL);")?;
        let management = console.action("desktopSessions", list.clone()).await?;
        assert_eq!(
            management["surfaces"][0]["sessions"][0]["title"],
            "本机标题"
        );
        assert_eq!(management["surfaces"][0]["connected"], false);
        assert!(!management.to_string().contains("private-"));
        for (field, value) in [
            ("operation", "settings"),
            ("operation", "permission"),
            ("operation", "catalog"),
            ("home", "other"),
            ("entry", "other"),
        ] {
            let mut invalid = list.clone();
            invalid[field] = json!(value);
            assert!(console.action("desktopSessions", invalid).await.is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn desktop_session_inventory_is_read_only_when_gateway_is_stopped() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        for action in ["list", "clients"] {
            let inventory = console
                .action("desktopSessions", json!({"action":action}))
                .await?;
            assert!(inventory["clients"].is_array());
            assert!(
                inventory["clients"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|client| client["enabled"] == false && client["connected"] == false)
            );
            assert_eq!(inventory["gatewayRunning"], false);
        }
        Ok(())
    }

    #[tokio::test]
    async fn codex_identity_uses_direct_access_without_a_desktop_gateway() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        assert!(console.action("codexIdentity", Value::Null,).await.is_err());
        assert_eq!(console.snapshot().await?["runtime"]["running"], false);
        Ok(())
    }

    #[tokio::test]
    async fn codex_quota_rejects_client_parameters_without_starting_a_gateway() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        assert!(
            console
                .action("codexQuota", json!({"refresh":true}))
                .await
                .is_err()
        );
        assert_eq!(console.snapshot().await?["runtime"]["running"], false);
        Ok(())
    }

    #[tokio::test]
    async fn codex_catalog_rejects_browser_selected_paths_and_providers() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let error = console
            .action(
                "codexCatalog",
                json!({"cwd":"C:\\Users\\other","provider":"magpie"}),
            )
            .await
            .expect_err("the browser must not select a catalog path or provider");
        assert!(error.to_string().contains("不接受客户端参数"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_preflight_reports_blocked_without_starting_or_falling_back() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("missing-codex"))?;

        let preflight = console.action("codexPreflight", Value::Null).await?;
        assert_eq!(preflight["status"], "blocked");
        assert_eq!(preflight["ownerVerified"], false);
        assert!(preflight["reason"].is_string());

        let catalog = console.action("codexCatalog", Value::Null).await?;
        assert_eq!(catalog["status"], "blocked");
        assert_eq!(catalog["ownerVerified"], false);
        assert_eq!(catalog["models"], json!([]));
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn desktop_client_panel_returns_stable_inventory_without_gateway_work() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let status = console
            .action("desktopSessions", json!({"action":"status"}))
            .await?;
        assert_eq!(status["gatewayRunning"], false);
        assert_eq!(status["deepseekHome"], "");
        assert_eq!(status["backends"]["claude"]["connected"], false);
        assert_eq!(status["backends"]["deepseek"]["connected"], false);

        for value in [
            json!({"action":"list"}),
            json!({"action":"clients"}),
            json!({"action":"scan","setup":false,"inventoryOnly":true}),
            json!({"action":"scan","setup":false,"inventoryOnly":false}),
        ] {
            let inventory = console.action("desktopSessions", value).await?;
            assert!(inventory["clients"].is_array());
            for client in inventory["clients"].as_array().unwrap() {
                assert_eq!(client["enabled"], false);
                assert_eq!(client["connected"], false);
                assert_eq!(client["running"], false);
                let local_claude = cfg!(all(windows, target_arch = "x86_64"))
                    && client["id"] == "claude"
                    && client["installed"] == true;
                assert_eq!(client["selectable"], local_claude);
                if local_claude {
                    assert_eq!(client["localDesktop"], true);
                    assert_eq!(client["setupStatus"], "needs-initialization");
                    assert_eq!(client["canQuitDesktop"], false);
                }
                assert!(client["id"].is_string());
                assert!(client["setupStatus"].is_string());
            }
            assert_eq!(inventory["inventoryAvailable"], cfg!(windows));
            assert_eq!(inventory["gatewayRunning"], false);
        }

        let setup = console
            .action(
                "desktopSessions",
                json!({"action":"scan","setup":true,"inventoryOnly":false}),
            )
            .await
            .expect_err("Rust desktop must never set up a Gateway client");
        assert!(setup.to_string().contains("不支持 Gateway 客户端设置"));
        assert!(!console.directory.root().join("gateway.log").exists());
        assert!(!console.directory.root().join("claude-desktop").exists());
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn desktop_client_profiles_preserve_antigravity_surfaces_and_recheck_on_scan()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory.clone(), root.path().join("codex"))?;
        let list = json!({"action":"client-profiles","operation":"list"});
        let response = console.action("desktopSessions", list.clone()).await?;
        assert!(response["capabilities"].as_array().unwrap().iter().any(
            |capability| capability["family"] == "antigravity"
                && capability["supported"] == true
                && capability["kind"] == "default-application"
        ));
        let app = root.path().join("portable/Antigravity.exe");
        let ide = root.path().join("editor/Antigravity IDE.exe");
        for (path, name) in [(&app, "antigravity"), (&ide, "antigravity-ide")] {
            let resources = path.parent().unwrap().join("resources/app");
            std::fs::create_dir_all(&resources)?;
            std::fs::write(path, b"fixture")?;
            std::fs::write(
                resources.join("product.json"),
                json!({"applicationName":name}).to_string(),
            )?;
        }
        let save = |path: &Path| {
            json!({"action":"client-profiles","operation":"save",
            "family":"antigravity","kind":"default-application","application":path})
        };
        for (key, value) in [
            ("kind", json!("desktop-profile")),
            ("family", json!("claude")),
            ("operation", json!("delete")),
            ("home", json!("ignored")),
            ("enabled", json!(true)),
            ("application", json!("Antigravity.exe")),
            ("application", json!(r"\\host\share\Antigravity.exe")),
        ] {
            let mut invalid = save(&app);
            invalid[key] = value;
            assert!(
                console.action("desktopSessions", invalid).await.is_err(),
                "{key}"
            );
        }
        assert!(!directory.root().join("client-applications.json").exists());
        for path in [&app, &ide, &ide] {
            let response = console.action("desktopSessions", save(path)).await?;
            assert_eq!(response["entry"], "antigravity");
            let row = &response["instance"];
            assert_eq!(row["id"], "antigravity");
            assert_eq!(row["installed"], true);
            for key in ["enabled", "connected", "running", "selectable"] {
                assert_eq!(row[key], false);
            }
            assert_eq!(row["capabilities"]["management"], false);
            assert_eq!(row["capabilities"]["accounts"], false);
            assert!(!response.to_string().contains(".exe"));
        }
        let reopened = Directory::open(directory.root())?;
        let registered = reopened.client_applications()?;
        assert_eq!(registered.antigravity_app, Some(app.clone()));
        assert_eq!(registered.antigravity_ide, Some(ide.clone()));
        let restarted = Console::new(reopened, root.path().join("codex"))?;
        let scan = json!({"action":"scan","setup":false,"inventoryOnly":true});
        for path in [&app, &ide] {
            let inventory = restarted.action("desktopSessions", scan.clone()).await?;
            let rows: Vec<_> = inventory["clients"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["id"] == "antigravity")
                .collect();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["configured"], true);
            assert!(rows[0].get("application").is_none());
            std::fs::remove_file(path)?;
        }
        let stale = restarted.action("desktopSessions", scan).await?;
        assert!(
            stale["clients"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["id"] != "antigravity" || c["configured"] != true)
        );
        assert!(!directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn desktop_client_inventory_exposes_only_registered_zcode_install_presence() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let legacy = root.path().join("legacy");
        let application = legacy.join("portable/ZCode.exe");
        std::fs::create_dir_all(legacy.join("desktop-sessions"))?;
        std::fs::create_dir_all(
            application
                .parent()
                .context("test path missing parent")?
                .join("resources"),
        )?;
        std::fs::write(&application, b"synthetic executable fixture")?;
        std::fs::write(
            application.parent().unwrap().join("resources/app.asar"),
            b"fixture",
        )?;
        std::fs::write(
            legacy.join("desktop-sessions/settings.json"),
            serde_json::to_vec(&json!({
                "discovered":{"zcode":{"application":application}}
            }))?,
        )?;
        let mut console = Console::new(directory, root.path().join("codex"))?;
        console.set_legacy_data_dir(Some(legacy));

        let inventory = console
            .action("desktopSessions", json!({"action":"clients"}))
            .await?;
        let zcode = inventory["clients"]
            .as_array()
            .unwrap()
            .iter()
            .find(|client| client["id"] == "zcode")
            .context("verified saved ZCode install row is missing")?;
        assert_eq!(zcode["installed"], true);
        assert_eq!(zcode["enabled"], false);
        assert_eq!(zcode["connected"], false);
        assert_eq!(zcode["selectable"], false);
        assert!(zcode.get("executable").is_none());
        assert!(zcode.get("path").is_none());
        for client in inventory["clients"].as_array().unwrap() {
            let public_status = format!("{} {}", client["description"], client["reason"]);
            assert!(!public_status.contains("Rust"));
            assert!(!public_status.contains("Tauri"));
            assert!(!public_status.contains("尚未迁移"));
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn independent_codex_history_stays_with_the_selected_registration() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let default = root.path().join(".codex");
        let other = root.path().join(".codex-work");
        let thread = Uuid::new_v4();
        for home in [&default, &other] {
            create_codex_history_fixture(home, thread)?;
        }
        Connection::open(other.join("state_1.sqlite"))?
            .execute("UPDATE threads SET title = 'Independent'", [])?;
        let console = Console::new(directory.clone(), default.clone())?;
        let scan = json!({"action":"client-profiles","operation":"scan","family":"codex","kind":"codex-local"});
        let candidates = console.action("desktopSessions", scan.clone()).await?;
        assert_eq!(
            candidates["candidates"].as_array().unwrap().len(),
            1,
            "{candidates}"
        );
        let save = json!({"action":"client-profiles","operation":"save","family":"codex","kind":"codex-local","label":" Work ","home":other});
        let saved = console.action("desktopSessions", save.clone()).await?;
        let entry = &saved["entry"];
        assert_eq!(entry, &candidates["candidates"][0]["id"]);
        assert_eq!(saved["instance"]["name"], "Work");
        assert_eq!(saved["instance"]["capabilities"]["remove"], true);
        assert!(saved["instance"].get("home").is_none());
        assert!(console.action("desktopSessions", save).await.is_err());
        assert_eq!(
            console.action("desktopSessions", scan).await?["candidates"],
            json!([])
        );
        let console = Console::new(Directory::open(directory.root())?, default)?;
        let rows = console
            .action("desktopSessions", json!({"action":"clients"}))
            .await?;
        assert!(
            rows["clients"]
                .as_array()
                .unwrap()
                .contains(&saved["instance"])
        );
        let list = console
            .action("codexSessions", json!({"entry":entry}))
            .await?;
        assert_eq!(list["sessions"][0]["title"], "Independent");
        let query = json!({"thread":thread,"entry":entry,"limit":1});
        let first = console.action("codexHistory", query.clone()).await?;
        assert_eq!(first["session"]["title"], "Independent");
        let cursor = first["before"].as_str().context("missing cursor")?;
        let second = console
            .action(
                "codexHistory",
                json!({"thread":thread,"entry":entry,"before":cursor,"limit":1}),
            )
            .await?;
        assert_eq!(second["rows"][0]["text"], "Question");
        let default_page = console
            .action(
                "codexHistory",
                json!({"thread":thread,"before":cursor,"limit":1}),
            )
            .await?;
        assert_eq!(default_page["session"]["title"], "Local thread");
        assert_eq!(default_page["reset"], true);
        assert!(
            console
                .action(
                    "codexSessionResume",
                    json!({"thread":thread,"entry":entry,"activate":true})
                )
                .await
                .is_err()
        );
        let moved = root.path().join("moved");
        std::fs::rename(&other, &moved)?;
        create_codex_history_fixture(&other, thread)?;
        assert!(console.action("codexHistory", query.clone()).await.is_err());
        let failure = console
            .action("accounts", json!({"action":"list","entry":entry}))
            .await
            .unwrap_err();
        assert!(failure.to_string().contains("身份已变化"));
        let remove = json!({"action":"client-profiles","operation":"remove","family":"codex","entry":entry,"confirmed":true});
        for (key, value) in [
            ("confirmed", json!(false)),
            ("family", json!("deepseek")),
            ("home", json!(other)),
            ("entry", json!("desktop")),
        ] {
            let mut invalid = remove.clone();
            invalid[key] = value;
            assert!(console.action("desktopSessions", invalid).await.is_err());
        }
        assert_eq!(
            &console.action("desktopSessions", remove.clone()).await?["removed"],
            entry
        );
        assert!(console.action("desktopSessions", remove).await.is_err());
        assert!(console.action("codexHistory", query).await.is_err());
        assert!(other.join("state_1.sqlite").is_file() && moved.join("state_1.sqlite").is_file());
        assert!(!directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_sessions_rejects_browser_selected_paths_and_database_options() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let error = console
            .action(
                "codexSessions",
                json!({"codexHome":"C:\\Users\\other","database":"other.db"}),
            )
            .await
            .expect_err("the browser must not select a Codex database");
        assert!(error.to_string().contains("不支持的字段"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_session_status_reports_missing_runtime_without_starting_it() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let thread = Uuid::new_v4();
        let console = Console::new(directory, root.path().join("codex"))?;

        let status = console
            .action("codexSessionStatus", json!({"thread":thread}))
            .await?;
        assert_eq!(status["thread"], thread.to_string());
        assert_eq!(status["loaded"], false);
        assert_eq!(status["reason"], "runtimeNotRunning");
        assert_eq!(status.get("proxyGeneration"), None);
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_session_status_rejects_untrusted_input_and_full_queue() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let thread = Uuid::new_v4();
        let console = Console::new(directory, root.path().join("codex"))?;

        for value in [
            json!(null),
            json!({}),
            json!({"thread":"not-a-uuid"}),
            json!({"thread":Uuid::nil()}),
            json!({"thread":thread,"cwd":"C:\\Users\\other"}),
            json!({"thread":3}),
        ] {
            assert!(console.action("codexSessionStatus", value).await.is_err());
        }

        let _permits = console.status_reads.clone().acquire_many_owned(4).await?;
        let error = console
            .action("codexSessionStatus", json!({"thread":thread}))
            .await
            .expect_err("session status reads must reject a full bounded queue");
        assert!(error.to_string().contains("状态读取队列已满"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_diagnostics_is_local_read_only_and_strict() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        let thread = Uuid::new_v4();
        create_codex_history_fixture(&home, thread)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, home.clone())?;

        let all = console.action("codexDiagnostics", Value::Null).await?;
        assert_eq!(all["status"], "ok");
        assert_eq!(all["phase"], "discovery");
        assert_eq!(all["counts"]["visible"], 1);
        assert_eq!(all["counts"]["cli"], 1);
        assert_eq!(all["target"], Value::Null);

        let target = console
            .action("codexDiagnostics", json!({"thread":thread}))
            .await?;
        assert_eq!(target["target"]["found"], true);
        assert_eq!(target["target"]["origin"], "cli");
        assert_eq!(target["target"]["read"], "ready");

        for value in [
            json!({"thread":Uuid::nil()}),
            json!({"thread":thread,"cwd":"C:\\Users\\other"}),
            json!({"thread":"not-a-uuid"}),
        ] {
            assert!(
                console.action("codexDiagnostics", value).await.is_err(),
                "diagnostics must reject untrusted request fields"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn codex_revisions_are_bounded_local_read_only_and_strict() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        let thread = Uuid::new_v4();
        create_codex_history_fixture(&home, thread)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, home)?;

        let result = console
            .action("codexRevisions", json!({"threads":[thread]}))
            .await?;
        assert!(result["database"].as_u64().is_some());
        assert_eq!(result["sessions"].as_array().map(Vec::len), Some(1));
        assert_eq!(result["sessions"][0]["thread"], thread.to_string());
        assert!(result["sessions"][0]["revision"].as_u64().is_some());

        for value in [
            json!(null),
            json!({}),
            json!({"threads": [Uuid::nil()]}),
            json!({"threads": [thread], "cwd": "C:\\Users\\other"}),
            json!({"threads": [3]}),
            json!({"threads": vec![thread; 101]}),
        ] {
            assert!(
                console.action("codexRevisions", value).await.is_err(),
                "revision requests must reject untrusted or oversized input"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn codex_remote_hosts_are_read_only_and_reject_client_parameters() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let hosts = console.action("codexRemoteHosts", Value::Null).await?;
        assert_eq!(hosts["readOnly"], true);
        assert!(hosts["hosts"].as_array().is_some());
        assert_eq!(
            hosts["capabilities"]["sendText"],
            hosts["helper"]["available"]
        );
        assert_eq!(hosts["capabilities"]["stop"], hosts["helper"]["available"]);
        assert_eq!(hosts["capabilities"]["approvals"], false);
        for value in [
            json!({}),
            json!({"cwd":"C:\\Users\\other"}),
            json!({"write":true}),
        ] {
            assert!(
                console.action("codexRemoteHosts", value).await.is_err(),
                "remote host listing must reject client parameters"
            );
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_remote_send_and_stop_are_routed_through_the_pinned_helper() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();
        let request = Uuid::new_v4();

        for (action, value) in [
            (
                "codexRemoteSend",
                json!({"hostId":"remote:fixture","thread":thread,"request":request,"text":"hello"}),
            ),
            (
                "codexRemoteStop",
                json!({"hostId":"remote:fixture","thread":thread,"turn":"turn-fixture","request":request}),
            ),
        ] {
            let error = console
                .action(action, value)
                .await
                .expect_err("SSH writes must fail closed without the exact packaged helper");
            assert!(error.to_string().contains("没有可核验的远端助手"));
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_remote_writes_share_the_desktop_global_write_gate() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let _first = console.acquire_write_gate().await;
        let request = json!({
            "hostId":"remote:fixture",
            "thread":Uuid::new_v4(),
            "request":Uuid::new_v4(),
            "text":"hello"
        });
        let action = console.action("codexRemoteSend", request);
        tokio::pin!(action);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), &mut action)
                .await
                .is_err()
        );
        drop(_first);
        let error = action
            .await
            .expect_err("the queued remote write must proceed after the global gate releases");
        assert!(error.to_string().contains("没有可核验的远端助手"));
        Ok(())
    }

    #[tokio::test]
    async fn wsl_targets_are_read_only_enabled_safe_projection_and_never_execute() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let registry = WslTargetRegistry::open(&directory)?;
        let enabled = registry.register("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu")?;
        let disabled = registry.register("Debian", "bob", "/home/bob/.codex", "Debian")?;
        registry.set_enabled(&disabled.id, false)?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let result = console.action("wslTargets", Value::Null).await?;
        assert_eq!(result["readOnly"], true);
        assert_eq!(result["targets"].as_array().map(Vec::len), Some(1));
        assert_eq!(result["targets"][0]["id"], enabled.id);
        assert_eq!(result["targets"][0]["distribution"], "Ubuntu");
        assert_eq!(result["targets"][0]["user"], "alice");
        assert_eq!(result["targets"][0]["enabled"], true);
        assert!(result["targets"][0].get("codexHome").is_none());
        for value in [
            json!({}),
            json!({"distribution":"Ubuntu"}),
            json!({"write":true}),
        ] {
            assert!(
                console.action("wslTargets", value).await.is_err(),
                "WSL target listing must reject client parameters and mutations"
            );
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    #[tokio::test]
    async fn zcode_official_forget_clears_only_the_rust_login() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let auth_path = bridge_storage::zcode_login_path(directory.root());
        bridge_storage::save_zcode_login(&auth_path, "fixture.jwt", "zai", "Fixture")?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let before = console
            .action("zcodeOfficialAuthStatus", Value::Null)
            .await?;
        assert_eq!(before["configured"], true);
        assert_eq!(before["name"], "Fixture");
        assert!(!before.to_string().contains("fixture.jwt"));
        #[cfg(target_os = "linux")]
        assert_eq!(before["secureStorage"], "linux-secret-service");

        let status = console.action("zcodeOfficialForget", Value::Null).await?;

        assert_eq!(status["configured"], false);
        assert_eq!(status["connected"], false);
        assert!(!bridge_storage::read_zcode_login_status(&auth_path)?.configured);
        #[cfg(windows)]
        assert!(!auth_path.exists());
        #[cfg(unix)]
        assert!(auth_path.is_file());
        assert!(console.zcode_relay.lock().await.is_none());
        assert!(
            console
                .zcode_owner_guard
                .lock()
                .await
                .current_owner()
                .is_none()
        );
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[test]
    fn wsl_cli_environments_snapshot_preserves_identity_and_running_unknown() -> Result<()> {
        let target = WslTarget {
            id: "wsl:fixture".into(),
            distribution: "Ubuntu".into(),
            user: "alice".into(),
            codex_home: "/home/alice/.codex".into(),
            label: "Ubuntu dev".into(),
            enabled: true,
        };
        let ready = wsl_cli_environments_snapshot(
            bridge_domain::WslProvider::Codex,
            vec![target.clone().into()],
            Some(&["Ubuntu".into()]),
        )?;
        assert_eq!(ready["provider"], "codex");
        assert_eq!(ready["environments"][0]["id"], "wsl:fixture");
        assert_eq!(ready["environments"][0]["configDir"], "/home/alice/.codex");
        assert_eq!(ready["environments"][0]["running"], true);
        assert_eq!(
            wsl_cli_environments_snapshot(
                bridge_domain::WslProvider::Codex,
                vec![target.into()],
                None
            )?["environments"][0]["running"],
            Value::Null
        );
        Ok(())
    }

    #[tokio::test]
    async fn cli_access_rejects_writes_unknown_fields_and_other_providers() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        for value in [
            Value::Null,
            json!({"action":"wslAccounts","provider":"codex","operation":"list"}),
            json!({"action":"wslAccounts","provider":"codex","operation":"environments","write":true}),
            json!({"action":"wslAccounts","provider":"deepseek","operation":"environments"}),
            json!({"action":"wslAccounts","provider":"claude","operation":"switch","entry":"invalid"}),
            json!({"action":"wslAccounts","provider":"codex","operation":"list","entry":"invalid","home":"/tmp"}),
        ] {
            assert!(console.action("cliAccess", value).await.is_err());
        }
        Ok(())
    }

    #[test]
    fn wsl_running_snapshot_is_passive_and_fail_closed() {
        let ready = wsl_running_snapshot(Ok(vec!["Ubuntu".into(), "Debian".into()]));
        assert_eq!(ready["status"], "ready");
        assert_eq!(ready["distributions"], json!(["Ubuntu", "Debian"]));
        assert_eq!(ready["passive"], true);

        let unknown = wsl_running_snapshot(Err(std::io::Error::other("probe failed")));
        assert_eq!(unknown["status"], "unknown");
        assert_eq!(unknown["distributions"], json!([]));
        assert_eq!(unknown["passive"], true);

        let too_many = wsl_running_snapshot(Ok((0..65).map(|id| format!("wsl-{id}")).collect()));
        assert_eq!(too_many["status"], "unknown");
        assert_eq!(too_many["distributions"], json!([]));
    }

    #[tokio::test]
    async fn wsl_running_distributions_rejects_client_parameters() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        for value in [
            json!({}),
            json!({"distribution":"Ubuntu"}),
            json!({"write":true}),
        ] {
            assert!(
                console
                    .action("wslRunningDistributions", value)
                    .await
                    .is_err()
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn cli_creation_projects_are_local_scoped_and_refuse_replaced_directories() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        create_codex_history_fixture(&home, Uuid::new_v4())?;
        let console = Console::new(Directory::open(root.path().join("settings"))?, home.clone())?;
        let action = "codexCliCreation";
        let projects = json!({"operation":"projects"});
        let listing = console.action(action, projects.clone()).await?;
        let first = &listing["projects"][0];
        assert_eq!(first["name"], "project");
        assert!(first.get("cwd").is_none());
        assert_eq!(console.action(action, projects.clone()).await?, listing);
        for field in ["home", "cwd", "entry", "hostId", "alias"] {
            let mut invalid = projects.clone();
            invalid[field] = json!("elsewhere");
            assert!(console.action(action, invalid).await.is_err());
        }
        std::fs::rename(home.join("project"), home.join("previous"))?;
        std::fs::create_dir(home.join("project"))?;
        let current = console.action(action, projects).await?;
        assert_ne!(first["key"], current["projects"][0]["key"]);
        let error = console
            .action(action, json!({"operation":"models","project":first["key"]}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("CLI 项目目录已变化"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_session_create_rejects_untrusted_fields_and_never_selects_browser_cwd()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let request = Uuid::new_v4();
        for value in [
            Value::Null,
            json!({}),
            json!({"id":Uuid::nil()}),
            json!({"id":request,"cwd":"C:\\Users\\other"}),
            json!({"id":request.to_string()}),
        ] {
            assert!(
                console.action("codexSessionCreate", value).await.is_err(),
                "session creation must reject untrusted or incomplete input"
            );
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_live_commands_require_explicit_resume_and_strict_requests() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();
        let request = Uuid::new_v4();

        for value in [
            json!({"thread":thread,"activate":false}),
            json!({"thread":thread,"activate":true,"cwd":"C:\\Users\\other"}),
            json!({"thread":"not-a-uuid","activate":true}),
        ] {
            assert!(console.action("codexSessionResume", value).await.is_err());
        }
        let send_error = console
            .action(
                "codexSessionSend",
                json!({"thread":thread,"id":request,"text":"hello","unexpected":true}),
            )
            .await
            .expect_err("send must reject unknown fields before looking up a live session");
        assert!(send_error.to_string().contains("会话发送请求无效"));
        let send_error = console
            .action(
                "codexSessionSend",
                json!({"thread":thread,"id":request,"text":"hello"}),
            )
            .await
            .expect_err("send must not implicitly resume a thread");
        assert!(send_error.to_string().contains("请先明确恢复"));
        let error = console
            .action(
                "codexSessionContinueTask",
                json!({"thread":thread,"id":request,"turnId":"original","input":[]}),
            )
            .await
            .expect_err("continuation should reject caller-supplied native parameters");
        assert!(error.to_string().contains("继续任务请求无效"));
        for (action, value) in [
            (
                "codexSessionContinueTask",
                json!({"thread":thread,"id":request,"turnId":"original"}),
            ),
            ("codexSessionModes", json!({"thread":thread})),
            (
                "codexSessionSend",
                json!({"thread":thread,"id":request,"text":"plan","workMode":"plan"}),
            ),
            (
                "codexSessionGoal",
                json!({"thread":thread,"id":request,"change":{"action":"create","objective":"review"}}),
            ),
        ] {
            let error = console.action(action, value).await.unwrap_err();
            assert!(error.to_string().contains("请先明确恢复"), "{error}");
        }
        for change in [
            json!({"action":"create","objective":"review","origin":"automatic"}),
            json!({"action":"pause"}),
            json!({"action":"set","status":"active"}),
        ] {
            let error = console
                .action(
                    "codexSessionGoal",
                    json!({"thread":thread,"id":request,"change":change}),
                )
                .await
                .unwrap_err();
            assert!(error.to_string().contains("目标操作请求无效"));
        }
        let stop_error = console
            .action(
                "codexSessionStop",
                json!({"thread":thread,"id":request,"turn":"turn-1"}),
            )
            .await
            .expect_err("stop must not implicitly resume a thread");
        assert!(stop_error.to_string().contains("请先明确恢复"));
        let rename_error = console
            .action(
                "codexSessionRename",
                json!({"thread":thread,"id":request,"title":"release","extra":true}),
            )
            .await
            .expect_err("rename must reject unknown request fields");
        assert!(rename_error.to_string().contains("会话重命名请求无效"));
        let too_long = "x".repeat(121);
        for title in ["", "  ", "line\nbreak", too_long.as_str()] {
            assert!(
                console
                    .action(
                        "codexSessionRename",
                        json!({"thread":thread,"id":request,"title":title}),
                    )
                    .await
                    .is_err(),
                "invalid rename title should fail before requiring a live session"
            );
        }
        let rename_error = console
            .action(
                "codexSessionRename",
                json!({"thread":thread,"id":request,"title":"release"}),
            )
            .await
            .expect_err("rename must not implicitly resume a thread");
        assert!(rename_error.to_string().contains("请先明确恢复"));
        assert!(console.directory.root().join("receipts.sqlite").is_file());
        Ok(())
    }

    #[test]
    fn codex_send_reference_contract_is_project_scoped_and_builds_the_operation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("project");
        std::fs::create_dir(&project)?;
        std::fs::write(project.join("hello.txt"), "hello")?;

        let info = workspace::info(&project, "hello.txt").map_err(anyhow::Error::msg)?;
        let absolute_path = info["absolutePath"]
            .as_str()
            .context("workspace info must return an absolute path")?;
        let request_id = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let request: CodexSessionSendRequest = serde_json::from_value(json!({
            "thread":thread,
            "id":request_id,
            "text":"inspect",
            "references":[{"path":"hello.txt","absolutePath":absolute_path}]
        }))?;
        let references = workspace::resolve_references(&project, request.references)
            .map_err(anyhow::Error::msg)?;
        let operation = Operation::Send {
            text: request.text,
            work_mode: request.work_mode,
            skills: request.skills,
            references: references.clone(),
            attachments: Vec::new(),
        };
        assert!(matches!(
            operation,
            Operation::Send { references: actual, .. } if actual == references
        ));

        let unknown = serde_json::from_value::<CodexSessionSendRequest>(json!({
            "thread":thread,
            "id":request_id,
            "text":"inspect",
            "references":[],
            "root":"C:\\Users\\other"
        }));
        assert!(unknown.is_err());

        for path in ["/etc/passwd", "../secret", "folder/../../secret"] {
            let input = workspace::ReferenceInput {
                path: path.into(),
                absolute_path: absolute_path.into(),
                scope: "project".into(),
            };
            assert!(
                workspace::resolve_references(&project, vec![input]).is_err(),
                "{path}"
            );
        }

        let mut changed = workspace::ReferenceInput {
            path: "hello.txt".into(),
            absolute_path: absolute_path.into(),
            scope: "project".into(),
        };
        changed.absolute_path.push_str("-changed");
        assert!(workspace::resolve_references(&project, vec![changed]).is_err());
        assert!(
            workspace::resolve_references(
                &project,
                vec![
                    workspace::ReferenceInput {
                        path: "hello.txt".into(),
                        absolute_path: absolute_path.into(),
                        scope: "project".into(),
                    },
                    workspace::ReferenceInput {
                        path: "hello.txt".into(),
                        absolute_path: absolute_path.into(),
                        scope: "project".into(),
                    }
                ]
            )
            .is_err()
        );

        let mut too_many = Vec::new();
        for index in 0..11 {
            let name = format!("file-{index}.txt");
            std::fs::write(project.join(&name), "x")?;
            let info = workspace::info(&project, &name).map_err(anyhow::Error::msg)?;
            too_many.push(workspace::ReferenceInput {
                path: name,
                absolute_path: info["absolutePath"]
                    .as_str()
                    .context("workspace info must return an absolute path")?
                    .into(),
                scope: "project".into(),
            });
        }
        assert!(workspace::resolve_references(&project, too_many).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = root.path().join("outside.txt");
            std::fs::write(&outside, "secret")?;
            symlink(&outside, project.join("linked.txt"))?;
            let input = workspace::ReferenceInput {
                path: "linked.txt".into(),
                absolute_path: outside.to_string_lossy().into(),
                scope: "project".into(),
            };
            assert!(workspace::resolve_references(&project, vec![input]).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn codex_model_commands_require_explicit_resume_and_strict_requests() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();

        let error = console
            .action(
                "codexSessionModelCatalog",
                json!({"thread":thread,"cwd":"C:\\Users\\other"}),
            )
            .await
            .expect_err("model catalog must reject browser-selected fields");
        assert!(error.to_string().contains("会话模型目录请求无效"));
        let error = console
            .action("codexSessionModelCatalog", json!({"thread":thread}))
            .await
            .expect_err("model catalog must not implicitly resume a thread");
        assert!(error.to_string().contains("请先明确恢复"));

        let error = console
            .action(
                "codexSessionModel",
                json!({"thread":thread,"model":"gpt-test","effort":"high","fastMode":false}),
            )
            .await
            .expect_err("model settings must not implicitly resume a thread");
        assert!(error.to_string().contains("请先明确恢复"));
        let error = console
            .action(
                "codexSessionModel",
                json!({"thread":thread,"model":"gpt-test","unexpected":true}),
            )
            .await
            .expect_err("model settings must reject unknown fields");
        assert!(error.to_string().contains("会话模型设置请求无效"));
        Ok(())
    }

    #[tokio::test]
    async fn claude_history_commands_are_read_only_and_strict() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let error = console
            .action("claudeSessions", json!({"profile":"other"}))
            .await
            .expect_err("Claude list must not accept a browser-selected profile");
        assert!(
            error
                .to_string()
                .contains("Claude 会话列表不接受客户端参数")
        );
        let error = console
            .action("claudeHistory", json!({"id":""}))
            .await
            .expect_err("Claude history must reject an empty session id");
        assert!(error.to_string().contains("Claude 会话标识无效"));
        let error = console
            .action(
                "claudeHistory",
                json!({"id":"claude:fixture:session","unexpected":true}),
            )
            .await
            .expect_err("Claude history must reject unknown fields");
        assert!(error.to_string().contains("Claude 历史请求无效"));
        for target in [
            json!({"transport":"ssh", "hostId":"test", "alias":"untrusted"}),
            json!({"transport":"wsl", "hostId":"test", "configDir":"/tmp"}),
            json!({"transport":"local", "hostId":"other"}),
            Value::Null,
        ] {
            assert!(
                console
                    .action("claudeSessions", json!({"target":target}))
                    .await
                    .is_err()
            );
            let history = json!({"id":"claude:remote-example:session", "target":target});
            assert!(console.action("claudeHistory", history).await.is_err());
        }
        let error = console
            .action(
                "claudeSessionModels",
                json!({
                    "id":"claude:local:00000000-0000-4000-8000-000000000241",
                    "ownerGeneration":Uuid::new_v4(),
                    "operationId":Uuid::new_v4(),
                    "cwd":"C:/attacker"
                }),
            )
            .await
            .expect_err("Claude model catalog must reject untrusted fields");
        assert!(error.to_string().contains("Claude 模型目录请求无效"));
        let error = console.action("claudeSessionSettings", json!({
            "id":format!("claude:local:{}", Uuid::new_v4()),
            "ownerGeneration":Uuid::new_v4(), "operationId":Uuid::new_v4(),
            "selection":{"model":"default", "modelCatalogIdentity":"a".repeat(64), "permissionMode":"plan"}
        })).await.expect_err("settings must not accept permission overrides");
        assert!(error.to_string().contains("Claude 模型设置请求无效"));
        Ok(())
    }

    #[tokio::test]
    async fn claude_live_commands_reject_untrusted_fields_before_starting_a_runtime() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let session = Uuid::new_v4();
        let operation = Uuid::new_v4();
        let guard = "a".repeat(64);

        let error = console
            .action(
                "claudeSessionResume",
                json!({
                    "id":format!("claude:local:{session}"),
                    "profileIdentity":guard,
                    "sessionGuard":guard,
                    "operationId":operation,
                    "binary":"C:/attacker/claude.exe"
                }),
            )
            .await
            .expect_err("Claude resume must reject caller-selected launch paths");
        assert!(error.to_string().contains("Claude 恢复请求无效"));

        let error = console
            .action(
                "claudeSessionSend",
                json!({
                    "id":format!("claude:local:{session}"),
                    "ownerGeneration":Uuid::new_v4(),
                    "operationId":operation,
                    "text":"hello",
                    "cwd":"C:/attacker"
                }),
            )
            .await
            .expect_err("Claude send must reject caller-selected working directories");
        assert!(error.to_string().contains("Claude 发送请求无效"));

        let error = console
            .action(
                "claudeSessionStop",
                json!({
                    "id":format!("claude:local:{session}"),
                    "ownerGeneration":Uuid::new_v4(),
                    "operationId":operation,
                    "pid":1234
                }),
            )
            .await
            .expect_err("Claude stop must reject caller-selected process IDs");
        assert!(error.to_string().contains("Claude 停止请求无效"));

        let error = console
            .action(
                "claudeSessionCreate",
                json!({
                    "operationId":Uuid::new_v4(),
                    "cwd":"relative/project",
                    "text":"hello"
                }),
            )
            .await
            .expect_err("Claude create must reject a relative cwd before runtime access");
        assert!(error.to_string().contains("本机绝对路径"));
        let error = console
            .action(
                "claudeSessionCreate",
                json!({
                    "operationId":Uuid::new_v4(),
                    "cwd":"C:/workspace",
                    "text":"hello",
                    "binary":"C:/attacker/claude.exe"
                }),
            )
            .await
            .expect_err("Claude create must reject caller-selected executables");
        assert!(error.to_string().contains("Claude 新建会话请求无效"));
        assert!(console.claude_live_sessions.read().await.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn codex_approval_commands_require_live_owner_and_reject_async_shapes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();
        let request = json!("approval-1");

        let error = console
            .action(
                "codexSessionApprovals",
                json!({"thread":thread,"cwd":"C:\\Users\\other"}),
            )
            .await
            .expect_err("approval reads must reject browser-selected fields");
        assert!(error.to_string().contains("审批列表请求无效"));
        let error = console
            .action("codexSessionApprovals", json!({"thread":thread}))
            .await
            .expect_err("approval reads must not implicitly resume a thread");
        assert!(error.to_string().contains("请先明确恢复"));

        let error = console
            .action(
                "codexSessionRespond",
                json!({
                    "thread":thread,
                    "requestId":request,
                    "response":{"action":"skip","questionId":"q-1"}
                }),
            )
            .await
            .expect_err("async question responses are not native approvals");
        assert!(error.to_string().contains("审批回应请求无效"));
        let error = console
            .action(
                "codexSessionRespond",
                json!({
                    "thread":thread,
                    "requestId":request,
                    "response":{"decision":"accept"}
                }),
            )
            .await
            .expect_err("approval responses must require an attached live session");
        assert!(error.to_string().contains("请先明确恢复"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_async_question_commands_are_strict_and_never_implicitly_resume() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();

        let error = console
            .action(
                "codexSessionQuestions",
                json!({"thread":thread,"cwd":"C:\\Users\\other"}),
            )
            .await
            .expect_err("question reads must reject browser-selected fields");
        assert!(error.to_string().contains("异步问题请求无效"));
        let error = console
            .action("codexSessionQuestions", json!({"thread":thread}))
            .await
            .expect_err("question reads must require an attached live session");
        assert!(error.to_string().contains("请先明确恢复"));

        let error = console
            .action(
                "codexSessionAnswer",
                json!({
                    "thread":thread,
                    "requestId":"async:turn:item",
                    "answers":{"question-1":["answer"]},
                    "action":"skip"
                }),
            )
            .await
            .expect_err("answers must reject async skip and unknown fields");
        assert!(error.to_string().contains("异步问题回应请求无效"));
        let error = console
            .action(
                "codexSessionAnswer",
                json!({
                    "thread":thread,
                    "requestId":"async:turn:item",
                    "answers":{"question-1":["answer"]}
                }),
            )
            .await
            .expect_err("answers must not implicitly resume a thread");
        assert!(error.to_string().contains("请先明确恢复"));
        let mut skip = json!({"thread":thread,"requestId":"async:turn:item","questionId":"q-1"});
        let error = console
            .action("codexSessionSkipQuestion", skip.clone())
            .await
            .expect_err("skipping must not implicitly resume a thread");
        assert!(error.to_string().contains("请先明确恢复"));
        skip["answers"] = json!({});
        let error = console
            .action("codexSessionSkipQuestion", skip)
            .await
            .expect_err("skip must reject answer fields");
        assert!(error.to_string().contains("异步问题跳过请求无效"));
        Ok(())
    }

    #[test]
    fn codex_session_status_projection_is_read_only_and_hides_proxy_generation() -> Result<()> {
        let thread = Uuid::new_v4();
        let status = project_codex_session_status(
            thread,
            json!({
                "loaded":true,
                "threadId":thread,
                "source":"cli",
                "provider":"codex",
                "cwd":"C:\\workspace",
                "status":"inProgress",
                "ownerVerified":true,
                "proxyGeneration":42
            }),
            Some("turn-fixture".into()),
        )?;
        assert_eq!(status["thread"], thread.to_string());
        assert_eq!(status["loaded"], true);
        assert_eq!(status["source"], "cli");
        assert_eq!(status["status"], "inProgress");
        assert_eq!(status["ownerVerified"], true);
        assert_eq!(status["turn"], "turn-fixture");
        assert_eq!(status.get("proxyGeneration"), None);
        let without_turn = project_codex_session_status(
            thread,
            json!({"loaded":true,"threadId":thread,"status":"idle"}),
            None,
        )?;
        assert_eq!(without_turn["turn"], Value::Null);
        Ok(())
    }

    #[tokio::test]
    async fn codex_sessions_searches_pages_and_filters_archived_rows_from_the_local_index()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        let ids = create_codex_session_fixture(&home)?;
        let directory = Directory::open(root.path().join("profile"))?;
        directory.save(&Profile::new(home.clone(), 8787, "a-long-test-password")?)?;
        let console = Console::new(directory, home)?;

        let first = console
            .action(
                "codexSessions",
                json!({"query":"sEaRcH","offset":0,"archived":false}),
            )
            .await?;
        assert_eq!(first["sessions"].as_array().map(Vec::len), Some(20));
        assert_eq!(first["sessions"][0]["id"], ids[0].to_string());
        assert_eq!(first["sessions"][19]["id"], ids[19].to_string());
        assert_eq!(first["hasMore"], true);

        let next = console
            .action(
                "codexSessions",
                json!({"query":"search","offset":20,"archived":false}),
            )
            .await?;
        assert_eq!(next["sessions"].as_array().map(Vec::len), Some(2));
        assert_eq!(next["sessions"][0]["id"], ids[20].to_string());
        assert_eq!(next["sessions"][1]["id"], ids[21].to_string());
        assert_eq!(next["hasMore"], false);

        let archived = console
            .action(
                "codexSessions",
                json!({"query":"search","offset":0,"archived":true}),
            )
            .await?;
        assert_eq!(archived["sessions"].as_array().map(Vec::len), Some(1));
        assert_eq!(archived["sessions"][0]["title"], "Search archived");
        assert_eq!(archived["hasMore"], false);

        let workspace = console
            .action(
                "codexSessions",
                json!({"query":"unique-workspace","offset":0,"archived":false}),
            )
            .await?;
        assert_eq!(workspace["sessions"][0]["title"], "Workspace title");
        assert_eq!(workspace["sessions"][0]["source"], "cli");

        for value in [
            json!({"query":3,"offset":0,"archived":false}),
            json!({"query":"x".repeat(201),"offset":0,"archived":false}),
            json!({"query":"","offset":-1,"archived":false}),
            json!({"query":"","offset":4_294_967_296u64,"archived":false}),
            json!({"query":"","offset":0,"archived":"true"}),
        ] {
            assert!(console.action("codexSessions", value).await.is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn codex_subagents_only_read_the_selected_index() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        let thread = Uuid::new_v4();
        create_codex_history_fixture(&home, thread)?;
        let child = Uuid::new_v4();
        let file = home.join("sessions/child.jsonl");
        std::fs::write(
            &file,
            json!({"type":"session_meta","payload":{"id":child}}).to_string(),
        )?;
        Connection::open(home.join("state_1.sqlite"))?.execute(
            "INSERT INTO threads VALUES(?1,'/unused',0,?2,1,'Child',?3,'openai')",
            rusqlite::params![
                child.to_string(),
                file.to_str(),
                json!({"subagent":{"thread_spawn":{"parent_thread_id":thread}}}).to_string()
            ],
        )?;
        let console = Console::new(Directory::open(root.path().join("profile"))?, home)?;
        let list = console
            .action("codexSubagents", json!({"thread":thread}))
            .await?;
        assert_eq!(list["agents"][0]["id"], child.to_string());
        let detail = console
            .action("codexSubagents", json!({"thread":thread,"id":child}))
            .await?;
        assert_eq!(detail["saved"], true);
        assert_eq!(detail["turns"], json!([]));
        for request in [
            json!({"thread":child}),
            json!({"thread":thread,"path":"elsewhere"}),
            json!({"thread":thread,"hostId":"unregistered"}),
            json!({"thread":thread,"hostId":"remote:one","entry":"desktop"}),
        ] {
            assert!(console.action("codexSubagents", request).await.is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn codex_history_is_read_only_paged_and_scoped_to_an_indexed_thread() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let thread = Uuid::new_v4();
        create_codex_history_fixture(&home, thread)?;
        let directory = Directory::open(root.path().join("profile"))?;
        directory.save(&Profile::new(home.clone(), 8787, "a-long-test-password")?)?;
        let console = Console::new(directory, home)?;

        let first = console
            .action(
                "codexHistory",
                json!({"thread":thread,"before":null,"limit":1}),
            )
            .await?;
        assert_eq!(first["session"]["id"], thread.to_string());
        assert_eq!(first["session"]["title"], "Local thread");
        assert_eq!(first["rows"][0]["text"], "Answer");
        assert_eq!(first["rows"][0]["role"], "assistant");
        assert_eq!(first["rows"][0].get("cursor"), None);
        assert_eq!(first["hasMore"], true);
        let before = first["before"]
            .as_str()
            .context("history page did not return an earlier-page cursor")?
            .to_owned();

        let earlier = console
            .action(
                "codexHistory",
                json!({"thread":thread,"before":before,"limit":1}),
            )
            .await?;
        assert_eq!(earlier["rows"][0]["text"], "Question");
        assert_eq!(earlier["rows"][0]["role"], "user");
        assert_eq!(earlier["hasMore"], false);
        let reset = console
            .action(
                "codexHistory",
                json!({"thread":thread,"before":"stale-cursor","limit":1}),
            )
            .await?;
        assert_eq!(reset["reset"], true);
        assert_eq!(reset["rows"][0]["text"], "Answer");
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[test]
    fn codex_history_projects_bounded_activity_without_sensitive_fields() -> Result<()> {
        let activity = Activity {
            kind: "commandExecution".into(),
            title: "执行命令".into(),
            text: "cargo test".into(),
            output: "ok".into(),
            exit_code: Some(0),
            status: Some("completed".into()),
            tool_name: None,
            activity_type: None,
            activity_files: vec![bridge_domain::ActivityFile {
                path: "src/lib.rs".into(),
                added: 3,
                removed: 1,
            }],
            command_actions: vec![bridge_domain::CommandAction {
                action_type: Some("run".into()),
            }],
        };
        let projected = project_history_activity(&activity);
        assert_eq!(projected["kind"], "commandExecution");
        assert_eq!(projected["output"], "ok");
        assert_eq!(projected["files"][0]["path"], "src/lib.rs");
        assert_eq!(projected["commandActions"][0]["type"], "run");
        assert!(projected.get("apiKey").is_none());
        assert!(projected.get("token").is_none());
        Ok(())
    }

    #[tokio::test]
    async fn codex_history_rejects_browser_selected_paths_and_invalid_paging() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();

        for value in [
            json!({"thread":thread,"cwd":"C:\\Users\\other","limit":20}),
            json!({"thread":"not-a-uuid","before":null,"limit":20}),
            json!({"thread":thread,"before":null,"limit":0}),
            json!({"thread":thread,"before":"x".repeat(1_025),"limit":20}),
        ] {
            assert!(console.action("codexHistory", value).await.is_err());
        }
        let _permits = console.history_reads.clone().acquire_many_owned(4).await?;
        let error = console
            .action(
                "codexHistory",
                json!({"thread":thread,"before":null,"limit":20}),
            )
            .await
            .expect_err("history reads must reject work when the bounded queue is full");
        assert!(error.to_string().contains("读取队列已满"));
        Ok(())
    }

    #[test]
    fn codex_account_list_projects_only_safe_read_only_identity_fields() -> Result<()> {
        let snapshot = codex_account_list_snapshot(json!({
            "status":"ready",
            "kind":"external",
            "name":"API · Magpie",
            "profile":"magpie-工作",
            "provider":"daily-route",
            "model":"route/模型",
            "email":"must-not-leak@example.invalid",
            "planType":"must-not-leak-plan",
            "baseUrl":"https://secret.example.invalid/v1",
            "apiKey":"secret-api-key",
            "token":"secret-token",
            "owner":"private-owner"
        }))?;

        assert_eq!(snapshot["readOnlySnapshot"], true);
        assert_eq!(snapshot["readOnlyDetails"], json!(["models"]));
        assert_eq!(snapshot["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["accounts"][0]["kind"], "external");
        assert_eq!(snapshot["accounts"][0]["readOnly"], true);
        assert_eq!(snapshot["activeId"], snapshot["current"]["id"]);
        assert_eq!(snapshot["current"]["profile"], "magpie-工作");
        assert_eq!(snapshot["current"]["provider"], "daily-route");
        assert_eq!(snapshot["current"]["model"], "route/模型");
        assert_eq!(snapshot["current"].get("email"), None);
        assert_eq!(snapshot["current"].get("planType"), None);
        let serialized = snapshot.to_string();
        for secret in [
            "must-not-leak@example.invalid",
            "must-not-leak-plan",
            "secret.example.invalid",
            "secret-api-key",
            "secret-token",
            "private-owner",
        ] {
            assert!(!serialized.contains(secret));
        }
        Ok(())
    }

    #[test]
    fn native_codex_account_snapshot_keeps_only_approved_chatgpt_identity() -> Result<()> {
        let snapshot = codex_account_list_snapshot(json!({
            "status":"ready",
            "kind":"chatgpt",
            "name":"person@example.invalid",
            "email":"person@example.invalid",
            "planType":"plus",
            "profile":"work",
            "provider":"openai",
            "model":"gpt-fixture",
            "accessToken":"secret-token"
        }))?;

        assert_eq!(snapshot["current"]["email"], "person@example.invalid");
        assert_eq!(snapshot["current"]["planType"], "plus");
        assert_eq!(snapshot["accounts"][0]["email"], "person@example.invalid");
        assert_eq!(snapshot["loginAccount"]["id"], snapshot["activeId"]);
        assert_eq!(snapshot["loginAccount"]["kind"], "chatgpt");
        assert_eq!(snapshot["loginAccount"]["details"], json!({}));
        assert_eq!(snapshot["managementRevision"], snapshot["activeId"]);
        assert!(
            !snapshot["accounts"][0]
                .as_object()
                .unwrap()
                .contains_key("status")
        );
        assert!(!snapshot.to_string().contains("secret-token"));
        Ok(())
    }

    #[test]
    fn read_only_account_usage_contract_rejects_unrelated_actions_and_inputs() -> Result<()> {
        let id = format!("codex-readonly-{}", "a".repeat(64));
        let valid = json!({
            "entry":"desktop",
            "action":"details",
            "id":id,
            "section":"usage",
            "refresh":false
        });
        assert_eq!(
            parse_read_only_account_details_request(valid.clone())?,
            (id.clone(), AccountDetailsSection::Usage, false)
        );
        let mut refresh = valid.clone();
        refresh["refresh"] = json!(true);
        assert_eq!(
            parse_read_only_account_details_request(refresh)?,
            (id.clone(), AccountDetailsSection::Usage, true)
        );
        let models = json!({
            "entry":"desktop",
            "action":"details",
            "id":id,
            "section":"models"
        });
        assert_eq!(
            parse_read_only_account_details_request(models)?,
            (id.clone(), AccountDetailsSection::Models, false)
        );
        for invalid in [
            json!({"entry":"desktop","action":"details","id":id,"section":"quota"}),
            json!({"entry":"codex:remote","action":"details","id":id,"section":"usage"}),
            json!({"entry":"desktop","action":"details","id":id,"section":"usage","provider":"codex"}),
            json!({"entry":"desktop","action":"details","id":"current-login","section":"usage"}),
            json!({"entry":"desktop","action":"details","id":id,"section":"usage","refresh":"true"}),
        ] {
            assert!(parse_read_only_account_details_request(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn active_read_only_model_catalog_projection_keeps_only_typed_catalog_fields() -> Result<()> {
        let snapshot = codex_account_list_snapshot(json!({
            "status":"ready",
            "kind":"external",
            "name":"Magpie fixture",
            "profile":"magpie-profile",
            "provider":"magpie",
            "model":"fixture/model"
        }))?;
        let id = snapshot["activeId"].as_str().unwrap().to_owned();
        let projected = codex_account_model_catalog_projection(
            snapshot.clone(),
            &id,
            json!({
                "status":"ready",
                "models":[{"id":"route/model-模型","name":"Model 名称","efforts":["low","high"]}],
                "modelSource":"magpie",
                "currentModel":"route/model-模型",
                "currentEffort":"high",
                "modelError":null,
                "apiKey":"fixture-secret-api-key",
                "baseUrl":"https://private.invalid/v1"
            }),
            123456,
        )?;
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["status"],
            "ready"
        );
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["modelSource"],
            "magpie"
        );
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["models"][0]["id"],
            "route/model-模型"
        );
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["cache"]["updatedAt"],
            123456
        );
        assert!(!projected.to_string().contains("fixture-secret-api-key"));
        assert!(!projected.to_string().contains("https://private.invalid"));
        assert!(
            codex_account_model_catalog_projection(
                snapshot,
                &"a".repeat(79),
                json!({"status":"ready","models":[],"modelSource":"codex"}),
                123456,
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn account_usage_projection_matches_original_overview_shape_without_identity_secrets()
    -> Result<()> {
        use bridge_codex::{
            CodexQuotaBucket, CodexQuotaSnapshot, CodexQuotaWindow, CodexQuotaWindowKind,
        };
        let quota = CodexQuotaSnapshot {
            status: "ready",
            updated_at: 123456,
            identity: serde_json::from_value(json!({
                "status":"ready",
                "kind":"chatgpt",
                "name":"person@example.invalid",
                "email":"person@example.invalid",
                "planType":"plus",
                "profile":"work",
                "provider":"openai",
                "model":"gpt-fixture",
                "accessToken":"secret-token",
                "owner":"private-owner"
            }))?,
            limits: vec![CodexQuotaBucket {
                id: "codex".into(),
                name: "Codex".into(),
                windows: vec![CodexQuotaWindow {
                    kind: CodexQuotaWindowKind::Primary,
                    remaining_percent: Some(63.0),
                    window_duration_mins: Some(300.0),
                    resets_at: Some(123999.0),
                }],
            }],
        };
        let (id, model, usage) = codex_account_usage_projection(quota.clone())?;
        assert_eq!(id.len(), 79);
        assert_eq!(model.as_deref(), Some("gpt-fixture"));
        assert!(id.starts_with("codex-readonly-"));
        assert_eq!(usage["status"], "ready");
        assert_eq!(usage["checkedAt"], 123456);
        assert_eq!(usage["updatedAt"], 123456);
        assert_eq!(usage["planType"], "plus");
        assert_eq!(usage["limits"][0]["windows"][0]["remainingPercent"], 63.0);
        assert_eq!(
            usage["limits"][0]["windows"][0]["windowDurationMins"],
            300.0
        );
        assert!(!usage.to_string().contains("secret-token"));
        assert!(!usage.to_string().contains("private-owner"));
        let mut external = quota;
        external.identity.kind = CodexIdentityKind::External;
        assert!(codex_account_usage_projection(external).is_err());
        Ok(())
    }

    #[test]
    fn legacy_desktop_open_targets_are_fixed_and_reject_arbitrary_addresses() {
        assert_eq!(
            desktop_external_url("project-home", "zh-CN").as_deref(),
            Some("https://github.com/try2love/codex-mobile-bridge")
        );
        assert_eq!(
            desktop_external_url("ntfy-help", "en").as_deref(),
            Some("https://docs.ntfy.sh/subscribe/phone/")
        );
        assert_eq!(
            desktop_external_url("setup-external", "en").as_deref(),
            Some("https://try2love.github.io/codex-mobile-bridge/setup.html?lang=en#external")
        );
        assert_eq!(desktop_external_url("setup-unknown", "en"), None);
        assert_eq!(desktop_external_url("https://evil.invalid", "en"), None);
        assert_eq!(desktop_external_url("data", "en"), None);
    }

    #[test]
    fn codex_account_switch_preflight_projection_is_redacted_and_non_authorizing() -> Result<()> {
        let profile = CodexProfileSnapshot {
            status: "ready",
            profile: Some("work".into()),
            provider: "openai".into(),
            model: Some("gpt-fixture".into()),
            source: "codex-app-server",
            model_source: ModelSource::Codex,
            owner_verified: true,
            read_only: true,
            token_accessed: false,
            config_write: false,
        };
        let projected = codex_account_switch_preflight_projection(
            &"a".repeat(32),
            "ready",
            false,
            codex_account_switch_target(Some("chatgpt"), Some("verified")),
            codex_account_switch_runtime(true, 2, Some(&profile)),
            "ready",
        );
        assert_eq!(projected["status"], "ready");
        assert_eq!(projected["eligible"], false);
        assert_eq!(projected["canSwitch"], false);
        assert_eq!(projected["readOnly"], true);
        assert_eq!(projected["target"]["credentialState"], "verified");
        assert_eq!(projected["idle"]["loadedThreads"], 2);
        assert_eq!(projected["profile"]["modelSource"], "codex");
        let serialized = projected.to_string();
        for secret in [
            "fixture-token",
            "https://secret.example.invalid",
            "C:\\Users\\private\\auth.json",
            "internal error body",
        ] {
            assert!(!serialized.contains(secret));
        }
        let unsafe_profile = CodexProfileSnapshot {
            profile: Some(r"C:\private\profile".into()),
            ..profile.clone()
        };
        assert_eq!(
            codex_account_switch_profile_rejection(&unsafe_profile),
            Some("codex_profile_unsupported")
        );
        let redacted_profile = codex_account_switch_preflight_projection(
            &"a".repeat(32),
            "blocked",
            false,
            codex_account_switch_target(Some("chatgpt"), Some("verified")),
            codex_account_switch_runtime(true, 0, Some(&unsafe_profile)),
            "codex_profile_unsupported",
        );
        assert!(redacted_profile["profile"]["profile"].is_null());
        assert!(!redacted_profile.to_string().contains(r"C:\private\profile"));
        let cc_switch_profile = CodexProfileSnapshot {
            profile: Some("CC-SWITCH".into()),
            ..profile.clone()
        };
        assert_eq!(
            codex_account_switch_profile_rejection(&cc_switch_profile),
            Some("external_controller_detected")
        );
        let magpie_profile = CodexProfileSnapshot {
            model_source: ModelSource::Magpie,
            ..profile
        };
        assert_eq!(
            codex_account_switch_profile_rejection(&magpie_profile),
            Some("external_controller_detected")
        );
        Ok(())
    }

    #[test]
    fn codex_account_switch_preflight_requires_a_stable_native_chatgpt_identity() {
        let identity = CodexIdentitySnapshot {
            status: "ready".into(),
            kind: CodexIdentityKind::Chatgpt,
            name: "person@example.invalid".into(),
            email: Some("person@example.invalid".into()),
            workspace_fingerprint: Some([1; 32]),
            plan_type: Some("plus".into()),
            profile: Some("work".into()),
            provider: "openai".into(),
            model: Some("gpt-fixture".into()),
        };
        assert_eq!(codex_account_switch_identity_rejection(&identity), None);

        for (kind, provider) in [
            (CodexIdentityKind::Api, "openai"),
            (CodexIdentityKind::External, "openai"),
            (CodexIdentityKind::SignedOut, "openai"),
            (CodexIdentityKind::Chatgpt, "magpie"),
        ] {
            let unsupported = CodexIdentitySnapshot {
                kind,
                provider: provider.into(),
                ..identity.clone()
            };
            assert_eq!(
                codex_account_switch_identity_rejection(&unsupported),
                Some("codex_identity_unsupported")
            );
        }

        let unavailable = CodexIdentitySnapshot {
            status: "unavailable".into(),
            ..identity
        };
        assert_eq!(
            codex_account_switch_identity_rejection(&unavailable),
            Some("codex_identity_unsupported")
        );
    }

    #[tokio::test]
    async fn codex_account_switch_preflight_rejects_untrusted_request_shapes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        for value in [
            json!(null),
            json!({}),
            json!({"id":"A".repeat(32)}),
            json!({"id":"a".repeat(31)}),
            json!({"id":"a".repeat(32),"kind":"chatgpt"}),
            json!({"id":42}),
        ] {
            assert!(
                console
                    .action("codexAccountSwitchPreflight", value)
                    .await
                    .is_err()
            );
        }
        let projected = console
            .action("codexAccountSwitchPreflight", json!({"id":"a".repeat(32)}))
            .await?;
        assert_eq!(projected["status"], "blocked");
        assert_eq!(projected["reason"], "legacy_archive_unavailable");
        assert_eq!(projected["canSwitch"], false);
        assert!(!projected.to_string().contains("Gateway"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_account_switch_preflight_rejects_api_targets_before_runtime_access() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let legacy = root.path().join("legacy");
        let accounts = legacy.join("accounts");
        let id = "a".repeat(32);
        std::fs::create_dir_all(accounts.join(&id))?;
        std::fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[{
                "id":id,
                "kind":"api",
                "name":"Saved API",
                "baseUrl":"https://api.example.test/v1",
                "model":"route/model"
            }]}))?,
        )?;
        let api_path = accounts.join(&id).join("api.json");
        std::fs::write(&api_path, br#"{"key":"fixture-secret-api-key"}"#)?;
        let index_before = std::fs::read(accounts.join("index.json"))?;
        let api_before = std::fs::read(&api_path)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let mut console = Console::new(directory, root.path().join("codex"))?;
        console.set_legacy_data_dir(Some(legacy));

        let projected = console
            .action("codexAccountSwitchPreflight", json!({"id":id}))
            .await?;
        assert_eq!(projected["status"], "blocked");
        assert_eq!(projected["reason"], "target_kind_unsupported");
        assert_eq!(projected["target"]["kind"], "api");
        assert_eq!(projected["target"]["credentialState"], "verified");
        assert!(!projected.to_string().contains("fixture-secret-api-key"));
        assert_eq!(std::fs::read(accounts.join("index.json"))?, index_before);
        assert_eq!(std::fs::read(&api_path)?, api_before);
        Ok(())
    }

    #[tokio::test]
    async fn codex_account_switch_preflight_fails_closed_for_unavailable_chatgpt_credentials()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let legacy = root.path().join("legacy");
        let accounts = legacy.join("accounts");
        let id = "b".repeat(32);
        std::fs::create_dir_all(accounts.join(&id))?;
        std::fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[{
                "id":id,
                "kind":"chatgpt",
                "name":"Saved ChatGPT",
                "email":"person@example.test",
                "accountId":"account-1",
                "tokenOwner":["account-1","subject-1","person@example.test"]
            }]}))?,
        )?;
        let index_before = std::fs::read(accounts.join("index.json"))?;
        let directory = Directory::open(root.path().join("profile"))?;
        let mut console = Console::new(directory, root.path().join("codex"))?;
        console.set_legacy_data_dir(Some(legacy));

        let projected = console
            .action("codexAccountSwitchPreflight", json!({"id":id}))
            .await?;
        assert_eq!(projected["status"], "blocked");
        assert_eq!(projected["reason"], "target_credentials_unavailable");
        assert_eq!(projected["target"]["kind"], "chatgpt");
        assert_eq!(projected["target"]["credentialState"], "unavailable");
        assert_eq!(std::fs::read(accounts.join("index.json"))?, index_before);
        assert!(!projected.to_string().contains("person@example.test"));
        Ok(())
    }

    #[tokio::test]
    async fn codex_account_switch_preflight_blocks_external_or_unknown_legacy_management()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let legacy = root.path().join("legacy");
        let accounts = legacy.join("accounts");
        let id = "e".repeat(32);
        std::fs::create_dir_all(accounts.join(&id))?;
        for (mode, projected_mode, expected_status, expected_reason) in [
            (
                "external",
                "external",
                "blocked",
                "target_management_external",
            ),
            (
                "manual-unknown",
                "unknown",
                "unknown",
                "target_management_unknown",
            ),
        ] {
            std::fs::write(
                accounts.join("index.json"),
                serde_json::to_vec(&json!({
                    "accessManagement":mode,
                    "accounts":[{
                        "id":id,
                        "kind":"chatgpt",
                        "name":"Saved ChatGPT",
                        "email":"private@example.test"
                    }]
                }))?,
            )?;
            let directory = Directory::open(root.path().join(format!("profile-{mode}")))?;
            let mut console = Console::new(directory, root.path().join("missing-codex"))?;
            console.set_legacy_data_dir(Some(legacy.clone()));

            let projected = console
                .action("codexAccountSwitchPreflight", json!({"id":id}))
                .await?;
            assert_eq!(projected["status"], expected_status);
            assert_eq!(projected["reason"], expected_reason);
            assert_eq!(projected["target"]["accessManagement"], projected_mode);
            assert_eq!(projected["eligible"], false);
            assert_eq!(projected["canSwitch"], false);
            assert!(!projected.to_string().contains("private@example.test"));
        }
        Ok(())
    }

    fn saved_chatgpt_fixture(legacy: &Path) -> Result<(String, &'static str)> {
        let accounts = legacy.join("accounts");
        let id = "c".repeat(32);
        let account_id = "account-fixture";
        let email = "person@example.test";
        let id_token =
            "header.eyJzdWIiOiJzdWJqZWN0LTEiLCJlbWFpbCI6InBlcnNvbkBleGFtcGxlLnRlc3QifQ.signature";
        std::fs::create_dir_all(accounts.join(&id))?;
        std::fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[{
                "id":id,
                "kind":"chatgpt",
                "name":"Saved ChatGPT",
                "email":email,
                "accountId":account_id,
                "tokenOwner":[account_id,"subject-1",email]
            }]}))?,
        )?;
        let auth_path = accounts.join(&id).join("auth.json");
        std::fs::write(
            &auth_path,
            serde_json::to_vec(&json!({"tokens":{
                "account_id":account_id,
                "access_token":"fixture-secret-access-token",
                "id_token":id_token
            }}))?,
        )?;
        Ok((id, id_token))
    }

    #[tokio::test]
    async fn codex_account_switch_preflight_verifies_credentials_but_stops_at_missing_runtime()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let legacy = root.path().join("legacy");
        let (id, id_token) = saved_chatgpt_fixture(&legacy)?;
        let accounts = legacy.join("accounts");
        let auth_path = accounts.join(&id).join("auth.json");
        let index_before = std::fs::read(accounts.join("index.json"))?;
        let auth_before = std::fs::read(&auth_path)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let mut console = Console::new(directory, root.path().join("missing-codex"))?;
        console.set_legacy_data_dir(Some(legacy));

        let projected = console
            .action("codexAccountSwitchPreflight", json!({"id":id}))
            .await?;
        assert_eq!(projected["status"], "blocked");
        assert_eq!(projected["reason"], "codex_runtime_unavailable");
        assert_eq!(projected["target"]["kind"], "chatgpt");
        assert_eq!(projected["target"]["credentialState"], "verified");
        assert_eq!(projected["eligible"], false);
        assert_eq!(projected["canSwitch"], false);
        for secret in [
            "fixture-secret-access-token",
            id_token,
            "person@example.test",
            "subject-1",
            "account-fixture",
        ] {
            assert!(!projected.to_string().contains(secret));
        }
        assert_eq!(std::fs::read(accounts.join("index.json"))?, index_before);
        assert_eq!(std::fs::read(auth_path)?, auth_before);
        Ok(())
    }

    #[test]
    fn signed_out_identity_has_no_fabricated_account_row() -> Result<()> {
        let snapshot = codex_account_list_snapshot(json!({
            "status":"ready","kind":"signedOut","name":"",
            "profile":"work","provider":"openai","model":"gpt-fixture"
        }))?;
        assert_eq!(snapshot["accounts"], json!([]));
        assert!(snapshot["activeId"].is_null());
        assert_eq!(snapshot["current"]["kind"], "signedOut");
        assert!(!snapshot.to_string().contains("codex-readonly-"));
        Ok(())
    }

    #[test]
    fn legacy_account_rows_are_appended_without_changing_active_identity() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts_dir = root.path().join("accounts");
        std::fs::create_dir_all(accounts_dir.join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"))?;
        std::fs::write(
            accounts_dir.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[{
                "id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "kind":"api",
                "name":"Saved API",
                "baseUrl":"https://api.example.test/v1",
                "model":"route/model"
            }]}))?,
        )?;
        std::fs::write(
            accounts_dir
                .join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .join("api.json"),
            br#"{"key":"fixture-secret-api-key"}"#,
        )?;
        let index_before = std::fs::read(accounts_dir.join("index.json"))?;
        let credential_before = std::fs::read(
            accounts_dir
                .join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .join("api.json"),
        )?;
        let mut snapshot = json!({
            "accounts":[{"id":"codex-readonly-active","kind":"api","name":"Current","readOnly":true}],
            "activeId":"codex-readonly-active"
        });
        let rows = read_legacy_account_index(&accounts_dir)?;
        let credential_states = read_legacy_account_credential_states(&accounts_dir, &rows)?;
        append_legacy_account_rows(&mut snapshot, &credential_states, rows)?;
        assert_eq!(snapshot["activeId"], "codex-readonly-active");
        assert_eq!(snapshot["accounts"].as_array().unwrap().len(), 2);
        assert_eq!(snapshot["accounts"][1]["saved"], true);
        assert_eq!(snapshot["accounts"][1]["readOnly"], true);
        assert_eq!(snapshot["accounts"][1]["credentialState"], "verified");
        assert!(!snapshot.to_string().contains("fixture-secret-api-key"));
        assert_eq!(
            std::fs::read(accounts_dir.join("index.json"))?,
            index_before
        );
        assert_eq!(
            std::fs::read(
                accounts_dir
                    .join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                    .join("api.json")
            )?,
            credential_before
        );
        Ok(())
    }

    #[test]
    fn legacy_account_credential_status_fails_closed_for_mismatch_and_missing_files() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let accounts_dir = root.path().join("accounts");
        let verified_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mismatch_id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let missing_id = "cccccccccccccccccccccccccccccccc";
        std::fs::create_dir_all(accounts_dir.join(verified_id))?;
        std::fs::create_dir_all(accounts_dir.join(mismatch_id))?;
        let verified_auth = json!({
            "tokens": {
                "account_id":"account-1",
                "access_token":"fixture-secret-access-token",
                "id_token":"header.eyJzdWIiOiJzdWJqZWN0LTEiLCJlbWFpbCI6InBlcnNvbkBleGFtcGxlLnRlc3QifQ.signature"
            }
        });
        let mismatched_auth = json!({
            "tokens": {
                "account_id":"account-1",
                "access_token":"fixture-secret-mismatched-token",
                "id_token":"header.eyJzdWIiOiJvdGhlci1zdWJqZWN0IiwiZW1haWwiOiJwZXJzb25AZXhhbXBsZS50ZXN0In0.signature"
            }
        });
        let make_row = |id: &str| {
            json!({
                "id":id,
                "kind":"chatgpt",
                "name":"Saved ChatGPT",
                "email":"person@example.test",
                "accountId":"account-1",
                "tokenOwner":["account-1","subject-1","person@example.test"]
            })
        };
        std::fs::write(
            accounts_dir.join("index.json"),
            serde_json::to_vec(
                &json!({"accounts":[make_row(verified_id),make_row(mismatch_id),make_row(missing_id)]}),
            )?,
        )?;
        let verified_path = accounts_dir.join(verified_id).join("auth.json");
        let mismatched_path = accounts_dir.join(mismatch_id).join("auth.json");
        std::fs::write(&verified_path, serde_json::to_vec(&verified_auth)?)?;
        std::fs::write(&mismatched_path, serde_json::to_vec(&mismatched_auth)?)?;
        let index_before = std::fs::read(accounts_dir.join("index.json"))?;
        let verified_before = std::fs::read(&verified_path)?;
        let mismatched_before = std::fs::read(&mismatched_path)?;
        let mut snapshot = json!({"accounts":[],"activeId":null});
        let rows = read_legacy_account_index(&accounts_dir)?;
        let credential_states = read_legacy_account_credential_states(&accounts_dir, &rows)?;

        append_legacy_account_rows(&mut snapshot, &credential_states, rows)?;

        let accounts = snapshot["accounts"].as_array().unwrap();
        assert_eq!(accounts[0]["credentialState"], "verified");
        assert_eq!(accounts[1]["credentialState"], "unavailable");
        assert_eq!(accounts[2]["credentialState"], "unavailable");
        let response = snapshot.to_string();
        assert!(!response.contains("fixture-secret-access-token"));
        assert!(!response.contains("fixture-secret-mismatched-token"));
        assert_eq!(
            std::fs::read(accounts_dir.join("index.json"))?,
            index_before
        );
        assert_eq!(std::fs::read(&verified_path)?, verified_before);
        assert_eq!(std::fs::read(&mismatched_path)?, mismatched_before);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn legacy_account_credential_status_rejects_linked_files() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let accounts_dir = root.path().join("accounts");
        let id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let account_dir = accounts_dir.join(id);
        std::fs::create_dir_all(&account_dir)?;
        std::fs::write(
            accounts_dir.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[{
                "id":id,
                "kind":"api",
                "name":"Saved API",
                "baseUrl":"https://api.example.test/v1",
                "model":"route/model"
            }]}))?,
        )?;
        let external_key = root.path().join("api.json");
        std::fs::write(&external_key, br#"{"key":"fixture-secret-api-key"}"#)?;
        symlink(&external_key, account_dir.join("api.json"))?;
        let mut snapshot = json!({"accounts":[],"activeId":null});
        let rows = read_legacy_account_index(&accounts_dir)?;
        let credential_states = read_legacy_account_credential_states(&accounts_dir, &rows)?;

        append_legacy_account_rows(&mut snapshot, &credential_states, rows)?;

        assert_eq!(snapshot["accounts"][0]["credentialState"], "unavailable");
        assert!(!snapshot.to_string().contains("fixture-secret-api-key"));
        Ok(())
    }

    #[tokio::test]
    async fn accounts_action_is_strictly_read_only_and_uses_direct_codex_access() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        for value in [
            json!({"entry":"desktop","action":"management","mode":"external"}),
            json!({"entry":"desktop","action":"list","resetForecast":"refresh"}),
            json!({"entry":"desktop","action":"list","apiKey":"secret"}),
            json!({"entry":"codex:remote","action":"list"}),
        ] {
            assert!(console.action("accounts", value).await.is_err());
        }
        let error = console
            .action(
                "accounts",
                json!({"entry":"desktop","action":"list","resetForecast":false}),
            )
            .await
            .expect_err("fixture has no active Codex app-server");
        assert!(!error.to_string().contains("Gateway"));
        assert_eq!(console.snapshot().await?["runtime"]["running"], false);
        Ok(())
    }

    #[test]
    fn codex_entry_toggle_accepts_only_local_enablement_without_quit() -> Result<()> {
        assert!(codex_entry_toggle(&json!({
            "action":"toggle-client","provider":"codex","enabled":true
        }))?);
        assert!(!codex_entry_toggle(&json!({
            "action":"toggle-client","provider":"codex","enabled":false,"quitDesktop":false
        }))?);
        assert!(
            codex_entry_toggle(&json!({
                "action":"toggle-client","provider":"codex","enabled":false,"quitDesktop":true
            }))
            .is_err()
        );
        assert!(
            codex_entry_toggle(&json!({
                "action":"toggle-client","provider":"claude","enabled":true
            }))
            .is_err()
        );
        assert!(
            codex_entry_toggle(&json!({
                "action":"toggle-client","provider":"codex","enabled":true,"initializeDesktop":true
            }))
            .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn client_gateway_toggle_is_rejected_in_desktop_mode() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        assert!(
            console
                .action(
                    "desktopSessions",
                    json!({"action":"toggle-client","provider":"codex","enabled":false}),
                )
                .await
                .is_err()
        );
        assert_eq!(console.snapshot().await?["runtime"]["running"], false);
        Ok(())
    }

    #[tokio::test]
    async fn desktop_gateway_reports_port_conflicts_and_can_retry() -> Result<()> {
        let root = tempfile::tempdir()?;
        let codex_home = root.path().join("codex");
        std::fs::create_dir(&codex_home)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let reserved = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = reserved.local_addr()?.port();
        directory.save(&Profile::new(codex_home, port, "a-long-test-password")?)?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let snapshot = console.snapshot().await?;
        assert_eq!(snapshot["desktopServiceMode"], "cli-only");
        assert_eq!(snapshot["runtime"]["available"], true);
        assert_eq!(snapshot["urls"], json!([]));
        assert_eq!(snapshot["runtime"]["portOccupied"], true);
        assert!(console.action("start", Value::Null).await.is_err());
        assert_eq!(console.snapshot().await?["runtime"]["running"], false);
        drop(reserved);
        console.action("start", Value::Null).await?;
        assert_eq!(console.snapshot().await?["runtime"]["running"], true);
        console.action("stop", Value::Null).await?;
        let _released = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        Ok(())
    }

    #[tokio::test]
    async fn desktop_language_can_be_selected_before_first_setup() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let console = Console::new(directory.clone(), home.clone())?;
        assert_eq!(console.action("language", Value::Null).await?, "zh-CN");
        console.action("setLanguage", json!("en")).await?;
        assert!(
            console
                .action("setLanguage", json!("invalid"))
                .await
                .is_err()
        );
        assert!(!directory.configured());
        assert_eq!(Directory::open(directory.root())?.desktop_language()?, "en");
        let request = json!({
            "preferences":{"codexHome":home},
            "auth":{"mode":"password","username":"admin","sessionHours":12,"password":bridge_storage::secret()}
        });
        console.action("save", request).await?;
        assert_eq!(directory.read()?.language, "en");
        console.action("setLanguage", json!("zh-CN")).await?;
        assert_eq!(directory.read()?.language, "zh-CN");
        assert_eq!(console.action("language", Value::Null).await?, "zh-CN");
        Ok(())
    }

    #[test]
    fn desktop_rejected_save_keeps_profile_and_notification_settings_together() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let profiles = Console::new(directory.clone(), home.clone())?.local_profiles();
        let mut request = json!({
            "preferences":{"codexHome":home},
            "auth":{"mode":"password","username":"admin","sessionHours":12,"password":bridge_storage::secret()},
            "notifications":{"enabled":true,"topic":"invalid topic"}
        });
        assert!(save(&profiles, request.clone()).is_err());
        assert!(!directory.configured());
        request["notifications"]["topic"] = json!("initial");
        save(&profiles, request.clone())?;
        request["auth"]["password"] = json!("");
        request["auth"]["username"] = json!("");
        request["notifications"]["topic"] = json!("changed");
        assert!(save(&profiles, request.clone()).is_err());
        assert_eq!(
            settings(directory.root()).map_err(notification_error)?["topic"],
            "initial"
        );
        request["auth"]["username"] = json!("new-user");
        request["notifications"]["topic"] = json!("invalid topic");
        assert!(save(&profiles, request).is_err());
        assert_eq!(directory.read()?.username, "admin");
        assert_eq!(
            settings(directory.root()).map_err(notification_error)?["topic"],
            "initial"
        );
        Ok(())
    }

    #[test]
    fn desktop_save_persists_explicit_gateway_autostart() -> Result<()> {
        let root = tempfile::tempdir()?;
        let codex_home = root.path().join("codex");
        std::fs::create_dir(&codex_home)?;
        let directory = Directory::open(root.path().join("profile"))?;
        directory.save(&Profile::new(
            codex_home.clone(),
            8787,
            &bridge_storage::secret(),
        )?)?;
        let preferences = json!({
            "codexHome":codex_home,
            "codexBin":"",
            "autoStart":false
        });
        let input = json!({
            "preferences":preferences,
            "auth":{"mode":"password","username":"admin","sessionHours":12,"password":""},
            "notifications":{}
        });

        let profiles = Console::new(directory.clone(), codex_home.clone())?.local_profiles();
        save(&profiles, input.clone())?;
        assert!(!directory.read()?.auto_start);

        let mut input = input;
        input["preferences"]["autoStart"] = json!(true);
        save(&profiles, input)?;
        assert!(directory.read()?.auto_start);
        Ok(())
    }

    #[tokio::test]
    async fn desktop_write_gate_serializes_mutating_operations() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let first = console.acquire_write_gate().await;
        let gate = console.write_gate.clone();
        let (ready, mut received) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _second = gate.lock_owned().await;
            let _ = ready.send(());
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut received)
                .await
                .is_err()
        );
        drop(first);
        tokio::time::timeout(Duration::from_secs(1), received).await??;
        task.await?;
        Ok(())
    }

    #[tokio::test]
    async fn git_commands_are_strictly_session_scoped_and_read_only() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();

        for (action, value, message) in [
            (
                "gitStatus",
                json!({"thread":thread,"repository":"C:\\Users\\other"}),
                "Git 状态请求无效",
            ),
            (
                "gitDiff",
                json!({"thread":thread,"path":"../outside","section":"unstaged","cwd":"C:\\Users\\other"}),
                "Git 差异请求无效",
            ),
            (
                "gitHistory",
                json!({"thread":thread,"reference":"all","limit":40,"root":"C:\\Users\\other"}),
                "Git 历史请求无效",
            ),
            (
                "gitCommitDetail",
                json!({"thread":thread,"revision":"deadbeef","root":"C:\\Users\\other"}),
                "Git 提交详情请求无效",
            ),
            (
                "gitHistoricalDiff",
                json!({"thread":thread,"revision":"deadbeef","path":"file","root":"C:\\Users\\other"}),
                "Git 历史差异请求无效",
            ),
            (
                "gitBranches",
                json!({"thread":thread,"root":"C:\\Users\\other"}),
                "Git 分支请求无效",
            ),
        ] {
            let error = console
                .action(action, value)
                .await
                .expect_err("Git commands must reject browser-selected paths and unknown fields");
            assert!(error.to_string().contains(message), "{action}: {error}");
        }

        for (action, value) in [
            ("gitStatus", json!({"thread":Uuid::nil()})),
            (
                "gitDiff",
                json!({"thread":Uuid::nil(),"path":"file","section":"unstaged"}),
            ),
            ("gitHistory", json!({"thread":Uuid::nil()})),
            (
                "gitCommitDetail",
                json!({"thread":Uuid::nil(),"revision":"deadbeef"}),
            ),
            (
                "gitHistoricalDiff",
                json!({"thread":Uuid::nil(),"revision":"deadbeef","path":"file"}),
            ),
            ("gitBranches", json!({"thread":Uuid::nil()})),
        ] {
            let error = console
                .action(action, value)
                .await
                .expect_err("Git commands must reject nil session IDs");
            assert!(
                error.to_string().contains("会话标识无效"),
                "{action}: {error}"
            );
        }

        let error = console
            .action("gitStatus", json!({"thread":thread}))
            .await
            .expect_err("Git commands must resolve the repository from Codex provenance");
        assert!(error.to_string().contains("Codex 工作区不可用"));
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn workspace_commands_are_strictly_session_scoped_and_bounded() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        let thread = Uuid::new_v4();
        create_codex_history_fixture(&home, thread)?;
        let project = home.join("project");
        std::fs::write(project.join("hello.txt"), "hello")?;
        std::fs::write(project.join("binary.bin"), [b'a', 0, b'b'])?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, home)?;

        let listing = console
            .action(
                "workspaceList",
                json!({"thread":thread,"path":"","hidden":false,"search":"hello","offset":0,"sort":"name-asc"}),
            )
            .await?;
        assert_eq!(listing["entries"][0]["path"], "hello.txt");
        assert_eq!(listing["entries"][0]["kind"], "file");

        let info = console
            .action("workspaceInfo", json!({"thread":thread,"path":"hello.txt"}))
            .await?;
        assert_eq!(info["projectPath"], "hello.txt");
        assert_eq!(info["kind"], "file");
        assert_eq!(info["size"], 5);

        let preview = console
            .action(
                "workspacePreview",
                json!({"thread":thread,"path":"hello.txt"}),
            )
            .await?;
        assert_eq!(preview["kind"], "text");
        assert_eq!(preview["text"], "hello");

        for (action, value, message) in [
            (
                "workspaceList",
                json!({"thread":thread,"root":"C:\\Users\\other"}),
                "工作区列表请求无效",
            ),
            (
                "workspaceInfo",
                json!({"thread":thread,"path":"hello.txt","cwd":"C:\\Users\\other"}),
                "工作区文件请求无效",
            ),
            (
                "workspacePreview",
                json!({"thread":thread,"path":"../outside","root":"C:\\Users\\other"}),
                "工作区预览请求无效",
            ),
        ] {
            let error = console.action(action, value).await.expect_err(
                "workspace commands must reject browser-selected roots and unknown fields",
            );
            assert!(error.to_string().contains(message), "{action}: {error}");
        }

        let error = console
            .action(
                "workspacePreview",
                json!({"thread":Uuid::nil(),"path":"hello.txt"}),
            )
            .await
            .expect_err("workspace commands must reject nil session IDs");
        assert!(error.to_string().contains("会话标识无效"));
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_profile_snapshot_is_read_only_and_rejects_client_parameters() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let error = console
            .action(
                "codexProfileSnapshot",
                json!({"profile":"other","token":"secret"}),
            )
            .await
            .expect_err("profile diagnostics must not accept client-selected config");
        assert!(
            error
                .to_string()
                .contains("Codex profile 诊断不接受客户端参数")
        );

        let error = console
            .action("codexProfileSnapshot", Value::Null)
            .await
            .expect_err("profile diagnostics require an existing verified app-server");
        assert!(!error.to_string().contains("secret"));
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn codex_session_skills_are_strictly_scoped_and_read_only() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;
        let thread = Uuid::new_v4();

        for (value, message) in [
            (
                json!({"thread":thread,"root":"C:\\Users\\other"}),
                "会话 Skill 目录请求无效",
            ),
            (
                json!({"thread":thread,"query":"line\nfeed"}),
                "Skill 搜索条件无效",
            ),
            (json!({"thread":thread,"limit":0}), "Skill 目录分页大小无效"),
            (
                json!({"thread":thread,"ids":["not-a-skill-id"]}),
                "Skill 标识无效",
            ),
            (
                json!({"thread":thread,"ids":vec!["a".repeat(64); 9]}),
                "最多保留 8 个已选 Skill",
            ),
        ] {
            let error = console
                .action("codexSessionSkills", value)
                .await
                .expect_err("Skill requests must reject unsafe client input");
            assert!(error.to_string().contains(message), "{error}");
        }

        let error = console
            .action(
                "codexSessionSkills",
                json!({"thread":Uuid::nil(),"query":"","limit":50}),
            )
            .await
            .expect_err("Skill requests must reject nil sessions");
        assert!(error.to_string().contains("会话标识无效"));

        let error = console
            .action("codexSessionSkills", json!({"thread":thread}))
            .await
            .expect_err("Skill requests must resolve Codex provenance before connecting");
        assert!(error.to_string().contains("Codex 工作区不可用"));
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn zcode_remote_history_actions_reject_paths_and_unbound_cursors() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, root.path().join("codex"))?;

        let bad_browse = console
            .action(
                "zcodeOfficialBrowse",
                json!({"workspacePath":"/private/project"}),
            )
            .await
            .expect_err("the session browser cannot accept renderer-supplied paths");
        assert!(bad_browse.to_string().contains("不接受客户端参数"));

        let extra_history_field = console
            .action(
                "zcodeOfficialHistory",
                json!({"sessionId":"sess-one","workspacePath":"/private/project"}),
            )
            .await
            .expect_err("history requests cannot select a path");
        assert!(extra_history_field.to_string().contains("不支持的字段"));

        let missing_generation = console
            .action("zcodeOfficialHistory", json!({"sessionId":"sess-one"}))
            .await
            .expect_err("first page must identify the relay that produced the list");
        assert!(missing_generation.to_string().contains("连接代次"));
        for mut fields in [
            json!({"beforeRowId":5}),
            json!({"revision":7}),
            json!({"logEpoch":"one"}),
            json!({"beforeRowId":5,"revision":7}),
            json!({"revision":7,"logEpoch":"one"}),
            json!({"beforeRowId":5,"revision":7,"logEpoch":""}),
            json!({"beforeRowId":9007199254740992_u64,"revision":7,"logEpoch":"one"}),
        ] {
            fields["relayGeneration"] = json!(uuid::Uuid::new_v4());
            fields["sessionId"] = json!("sess-one");
            let error = console
                .action("zcodeOfficialHistory", fields)
                .await
                .expect_err("invalid cursor");
            assert!(error.to_string().contains("游标无效"));
        }

        let no_relay = console
            .action("zcodeOfficialBrowse", Value::Null)
            .await
            .expect_err("browse requires an explicit verified Relay connection");
        assert!(no_relay.to_string().contains("请先连接 ZCode 官方远控"));
        assert!(console.zcode_relay.lock().await.is_none());
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[tokio::test]
    async fn zcode_official_link_command_binds_to_the_verified_local_mid() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let legacy = root.path().join("legacy");
        let zcode = root.path().join("zcode");
        std::fs::create_dir_all(legacy.join("desktop-sessions"))?;
        std::fs::create_dir_all(&zcode)?;
        std::fs::write(
            legacy.join("desktop-sessions/settings.json"),
            serde_json::to_vec(&json!({
                "discovered":{"zcode":{"dataDirectory":zcode}}
            }))?,
        )?;
        std::fs::write(
            zcode.join("telemetry-state.json"),
            br#"{"deviceMid":"machine-one"}"#,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [
                legacy.as_path(),
                &legacy.join("desktop-sessions"),
                zcode.as_path(),
            ] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        let mut console = Console::new(directory, root.path().join("codex"))?;
        console.set_legacy_data_dir(Some(legacy));
        let parsed = console
            .action(
                "zcodeOfficialParseLink",
                json!({"link":"https://zcode.z.ai/remote/v4?sid=session-one&mid=machine-one"}),
            )
            .await?;
        assert_eq!(parsed["sid"], "session-one");
        assert_eq!(parsed["mid"], "machine-one");
        assert_eq!(parsed["localMidVerified"], true);
        assert!(parsed.get("connected").is_none());
        assert!(parsed.get("available").is_none());
        assert!(parsed.get("reason").is_none());
        assert!(!parsed.to_string().contains("尚未迁移"));

        let saved = console
            .action(
                "zcodeOfficialSaveLink",
                json!({"link":" https://zcode.z.ai:443/remote/v4?sid=session-one&mid=machine-one "}),
            )
            .await?;
        assert_eq!(saved["configured"], true);
        assert_eq!(saved["localMidVerified"], true);
        let read = console.action("zcodeOfficialReadLink", Value::Null).await?;
        assert_eq!(read["url"], saved["url"]);
        assert_eq!(read["localMidVerified"], true);
        assert!(read.get("connected").is_none());
        assert!(read.get("available").is_none());
        assert!(read.get("reason").is_none());
        let auth_status = console
            .action("zcodeOfficialAuthStatus", Value::Null)
            .await?;
        assert_eq!(auth_status["configured"], false);
        assert!(auth_status.get("jwt").is_none());
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let prepare = console
                .action("zcodeOfficialPrepare", Value::Null)
                .await
                .expect("local-only prepare does not need a saved login to inspect readiness");
            assert_eq!(prepare["ready"], false);
            assert_eq!(prepare["ticketRequested"], false);
            assert_eq!(prepare["networkContacted"], false);
            assert_eq!(prepare["sid"], "session-one");
            assert_eq!(prepare["mid"], "machine-one");
            assert!(
                console
                    .zcode_owner_guard
                    .lock()
                    .await
                    .current_owner()
                    .is_none()
            );
            assert!(console.zcode_relay.lock().await.is_none());
            assert!(!bridge_storage::zcode_login_path(console.directory.root()).exists());
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let prepare_error = console
                .action("zcodeOfficialPrepare", Value::Null)
                .await
                .expect_err("unsupported-platform preflight must remain fail-closed");
            assert!(prepare_error.to_string().contains("当前平台尚未接入"));
        }

        let connect_error = console
            .action("zcodeOfficialConnect", Value::Null)
            .await
            .expect_err("connect must fail closed without a saved Rust login");
        assert!(!connect_error.to_string().trim().is_empty());
        assert!(console.zcode_relay.lock().await.is_none());
        assert!(
            console
                .zcode_owner_guard
                .lock()
                .await
                .current_owner()
                .is_none()
        );
        for name in [
            "zcode-official-auth.dpapi",
            "zcode-official-auth.sqlite3",
            ".credential-vault",
        ] {
            assert!(!console.directory.root().join(name).exists());
        }

        for action in ["zcodeOfficialConnect", "zcodeOfficialDisconnect"] {
            let error = console
                .action(action, json!({"token":"not-forwarded"}))
                .await
                .expect_err("connect and disconnect must accept only null");
            assert!(error.to_string().contains("不接受客户端参数"));
        }
        let disconnected = console
            .action("zcodeOfficialDisconnect", Value::Null)
            .await?;
        assert_eq!(disconnected["connected"], false);
        assert!(console.zcode_relay.lock().await.is_none());

        assert!(
            console
                .directory
                .root()
                .join("zcode-official.json")
                .is_file()
        );

        let invalid_save = console
            .action(
                "zcodeOfficialSaveLink",
                json!({"link":"https://zcode.z.ai/remote/v4?sid=session-one&mid=other-machine"}),
            )
            .await
            .expect_err("saving a link for another device must fail closed");
        assert!(invalid_save.to_string().contains("不匹配"));
        assert_eq!(
            console.action("zcodeOfficialReadLink", Value::Null).await?["url"],
            saved["url"]
        );

        let mismatch = console
            .action(
                "zcodeOfficialParseLink",
                json!({"link":"https://zcode.z.ai/remote/v4?sid=session-one&mid=other-machine"}),
            )
            .await
            .expect_err("ZCode links for another device must fail closed");
        assert!(mismatch.to_string().contains("不匹配"));

        for value in [
            json!({"link":"https://zcode.z.ai/remote/v4?sid=session-one&mid=machine-one&token=secret"}),
            json!({"link":"https://zcode.z.ai/remote/v4?sid=session-one&sid=other&mid=machine-one"}),
            json!({"link":"https://zcode.z.ai/remote/v4?sid=session-one&mid=machine-one","localMid":"machine-one"}),
        ] {
            assert!(
                console
                    .action("zcodeOfficialParseLink", value)
                    .await
                    .is_err()
            );
        }
        assert!(!console.directory.root().join("gateway.log").exists());
        Ok(())
    }

    #[test]
    fn zcode_connection_response_redacts_relay_owner_identifiers() -> Result<()> {
        let link =
            bridge_zcode::parse_link("https://zcode.z.ai/remote/v4?sid=device-sid&mid=device-mid")?;
        let mut guard = RelayOwnerGuard::default();
        let attempt = guard.begin_attempt(&link, "device-mid")?;
        let owner = guard.bind(
            attempt,
            bridge_zcode::RelayHandshakeEvidence {
                device_sid: "device-sid".to_owned(),
                device_mid: "device-mid".to_owned(),
                authenticated_sid: "device-sid".to_owned(),
                terminal_sid: "terminal-secret-id".to_owned(),
                pair_status: bridge_zcode::PairStatus::Matched,
                window_control_session_id: "window-secret-id".to_owned(),
                connection_id: "connection-secret-id".to_owned(),
            },
        )?;

        let response = zcode_connection_response(&owner);
        let serialized = serde_json::to_string(&response)?;
        assert_eq!(response["ready"], true);
        assert_eq!(response["sid"], "device-sid");
        assert_eq!(response["mid"], "device-mid");
        assert_eq!(response["owner"]["verified"], true);
        assert_eq!(response["owner"]["terminalSid"], "[redacted]");
        assert_eq!(response["owner"]["windowControlSessionId"], "[redacted]");
        assert_eq!(response["owner"]["connectionId"], "[redacted]");
        assert_eq!(response["readOnly"], true);
        for identifier in [
            "terminal-secret-id",
            "window-secret-id",
            "connection-secret-id",
        ] {
            assert!(!serialized.contains(identifier));
        }
        Ok(())
    }
}
