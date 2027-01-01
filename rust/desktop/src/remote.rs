pub(crate) mod claude;

use anyhow::{Context, Result, ensure};
use bridge_app::{
    Library, ModelCatalogReader, RemoteWriter, SessionObserver, WslRemoteLibraryFactory,
    WslRemoteWriterFactory,
};
use bridge_codex::{Codex, ManagedSshHost};
use bridge_domain::Search;
use bridge_domain::subagents::Subagents;
use bridge_storage::WslTarget;
use bridge_transport::{
    CreationQuery, CreationReply, HelperArtifact, HelperInstallOutcome, HelperTarget, Remote,
    RemoteCreator, SshRemoteLibraryFactory, install_ssh_helper, safe_confirmation_text,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

const REMOTE_READ_TIMEOUT: Duration = Duration::from_secs(30);
const REMOTE_HISTORY_TIMEOUT: Duration = Duration::from_secs(60);
const WSL_READ_TIMEOUT: Duration = Duration::from_secs(30);
const WSL_HISTORY_TIMEOUT: Duration = Duration::from_secs(60);
const WSL_STOP_TIMEOUT: Duration = Duration::from_secs(30);
const SSH_WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONCURRENT_SSH_READS: usize = 4;
const MAX_CONCURRENT_SSH_WRITES: usize = 1;
const MAX_CONCURRENT_WSL_WRITES: usize = 2;
const INSTALL_CONFIRMATION_TTL: Duration = Duration::from_secs(10 * 60);

pub struct RemoteAccess {
    helper: Option<HelperArtifact>,
    read_slots: Arc<Semaphore>,
    ssh_write_slots: Arc<Semaphore>,
    wsl_write_slots: Arc<Semaphore>,
    install_lock: Arc<Mutex<()>>,
}

pub enum CreationTarget {
    Ssh(PathBuf),
    Wsl(WslTarget),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreationRequest {
    pub host_id: String,
    pub query: CreationQuery,
}

#[derive(Debug)]
pub struct PendingInstallConfirmation {
    _guard: OwnedMutexGuard<()>,
    target: HelperTarget,
    home: PathBuf,
    host: ManagedSshHost,
    helper_version: String,
    helper_digest: String,
    expires_at: Instant,
}

impl PendingInstallConfirmation {
    pub fn prompt(&self) -> String {
        install_confirmation_prompt(
            &self.host,
            self.target,
            &self.helper_version,
            &self.helper_digest,
        )
    }

    fn matches(
        &self,
        home: &Path,
        host: &ManagedSshHost,
        helper_version: &str,
        helper_digest: &str,
        now: Instant,
    ) -> bool {
        self.expires_at > now
            && self.home.as_path() == home
            && &self.host == host
            && self.helper_version == helper_version
            && self.helper_digest == helper_digest
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteSessionsRequest {
    host_id: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteHistoryRequest {
    host_id: String,
    thread: Uuid,
    #[serde(default)]
    before: Option<String>,
    #[serde(default = "default_history_limit")]
    limit: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WslSessionsRequest {
    host_id: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WslHistoryRequest {
    host_id: String,
    thread: Uuid,
    #[serde(default)]
    before: Option<String>,
    #[serde(default = "default_history_limit")]
    limit: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WslObserveRequest {
    host_id: String,
    thread: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WslStopRequest {
    host_id: String,
    thread: Uuid,
    turn: String,
    request: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WslSendRequest {
    host_id: String,
    thread: Uuid,
    request: Uuid,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteObserveRequest {
    host_id: String,
    thread: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteStopRequest {
    host_id: String,
    thread: Uuid,
    turn: String,
    request: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteSendRequest {
    host_id: String,
    thread: Uuid,
    request: Uuid,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteInstallRequest {
    host_id: String,
}

fn default_history_limit() -> u16 {
    20
}

impl RemoteAccess {
    pub fn for_executable(executable: &Path) -> Self {
        Self::new(HelperArtifact::for_package(executable).ok())
    }

    pub fn unavailable() -> Self {
        Self::new(None)
    }
    pub fn gateway_factory(&self) -> Option<Arc<SshRemoteLibraryFactory>> {
        self.helper
            .as_ref()
            .map(|helper| Arc::new(SshRemoteLibraryFactory::from_artifact(helper.clone())))
    }

    fn new(helper: Option<HelperArtifact>) -> Self {
        Self {
            helper,
            read_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_SSH_READS)),
            ssh_write_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_SSH_WRITES)),
            wsl_write_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_WSL_WRITES)),
            install_lock: Arc::new(Mutex::new(())),
        }
    }

    fn acquire_read_slot(&self) -> Result<OwnedSemaphorePermit> {
        self.read_slots
            .clone()
            .try_acquire_owned()
            .context("SSH 读取并发队列已满")
    }

    fn acquire_install_lock(&self) -> Result<OwnedMutexGuard<()>> {
        self.install_lock
            .clone()
            .try_lock_owned()
            .context("SSH helper 部署已在进行中")
    }

    pub fn helper_summary(&self) -> Value {
        match &self.helper {
            Some(helper) => json!({
                "available":true,
                "version":helper.version(),
                "sha256":helper.digest(),
                "size":helper.size(),
                "platform":helper.target().platform(),
                "architecture":helper.target().architecture(),
            }),
            None => json!({
                "available":false,
                "reason":"资源缺失或校验失败",
            }),
        }
    }

    pub fn supports_wsl(&self) -> bool {
        cfg!(windows)
            && self
                .helper
                .as_ref()
                .is_some_and(|helper| helper.target() == HelperTarget::LinuxX64)
    }

    #[cfg(windows)]
    pub async fn wsl_profile(
        &self,
        provider: bridge_domain::WslProvider,
        profile: &bridge_storage::WslProfile,
        operation: bridge_transport::WslProfileOperation,
        connect: bool,
    ) -> Result<Option<bridge_transport::WslProfileProof>> {
        use bridge_transport::WslProfileOperation;
        ensure!(
            !connect || matches!(operation, WslProfileOperation::List),
            "WSL 连接操作无效"
        );
        let _permit = self.acquire_read_slot()?;
        let artifact = self.helper()?;
        let remote = Remote::wsl(
            &profile.distribution,
            &profile.user,
            &profile.config_dir,
            artifact.executable(),
            artifact.version(),
            artifact.digest(),
        )?;
        let running = bridge_platform::running_distributions()
            .await
            .context("无法核验 WSL 运行状态")?;
        if !connect && !running.contains(&profile.distribution) {
            return Ok(None);
        }
        let failed = if matches!(operation, WslProfileOperation::Change { .. }) {
            "未能确认 WSL 账号写入结果，请刷新后核对接入"
        } else {
            "无法核验所选 WSL 用户、配置目录或客户端"
        };
        let proof = tokio::time::timeout(WSL_READ_TIMEOUT, remote.wsl_profile(provider, operation))
            .await
            .context(failed)?
            .map_err(|_| anyhow::anyhow!(failed))?;
        Ok(Some(proof))
    }

    fn helper(&self) -> Result<&HelperArtifact> {
        self.helper
            .as_ref()
            .context("当前桌面包没有可核验的远端助手")
    }

    pub async fn list_sessions(&self, home: PathBuf, value: Value) -> Result<Value> {
        let input: RemoteSessionsRequest =
            serde_json::from_value(value).context("SSH 会话列表请求无效")?;
        validate_host_id(&input.host_id)?;
        ensure!(input.query.chars().count() <= 200, "SSH 会话查询过长");
        let _permit = self.acquire_read_slot()?;
        let helper = self.helper()?;
        let host = resolve_host(&home, &input.host_id).await?;
        let remote = Remote::ssh(&host.alias, helper)?;
        let page = tokio::time::timeout(
            REMOTE_READ_TIMEOUT,
            remote.list(Search {
                query: input.query,
                offset: input.offset,
                archived: false,
                source: None,
            }),
        )
        .await
        .context("SSH 会话列表读取超时")??;
        let mut page = serde_json::to_value(page)?;
        page["hostId"] = json!(input.host_id);
        if let Some(sessions) = page["sessions"].as_array_mut() {
            for session in sessions {
                session["hostId"] = json!(input.host_id);
            }
        }
        Ok(page)
    }

    pub async fn ssh_subagents(
        &self,
        home: &Path,
        host_id: &str,
        thread: Uuid,
        agent: Option<Uuid>,
    ) -> Result<Subagents> {
        validate_host_id(host_id)?;
        let _permit = self.acquire_read_slot()?;
        let host = resolve_host(home, host_id).await?;
        let remote = Remote::ssh(&host.alias, self.helper()?)?;
        let view = tokio::time::timeout(REMOTE_HISTORY_TIMEOUT, remote.subagents(thread, agent))
            .await
            .context("SSH 子智能体读取超时")??;
        ensure!(
            resolve_host(home, host_id).await? == host,
            "SSH 主机登记已变化"
        );
        Ok(view)
    }

    pub async fn wsl_subagents(
        &self,
        target: &WslTarget,
        thread: Uuid,
        agent: Option<Uuid>,
    ) -> Result<Subagents> {
        validate_wsl_host_id(&target.id)?;
        validate_wsl_target(target, &target.id)?;
        let _permit = self.acquire_read_slot()?;
        let library = SshRemoteLibraryFactory::from_artifact(self.helper()?.clone()).open_wsl(
            &target.distribution,
            &target.user,
            &target.codex_home,
        )?;
        ensure_wsl_distribution_running(&target.distribution).await?;
        tokio::time::timeout(WSL_HISTORY_TIMEOUT, library.subagents(thread, agent))
            .await
            .context("WSL 子智能体读取超时")?
    }

    pub async fn history_page(&self, home: PathBuf, value: Value) -> Result<Value> {
        let input: RemoteHistoryRequest =
            serde_json::from_value(value).context("SSH 历史读取请求无效")?;
        validate_host_id(&input.host_id)?;
        ensure!(!input.thread.is_nil(), "SSH 会话标识无效");
        ensure!((1..=100).contains(&input.limit), "SSH 历史页大小无效");
        if let Some(before) = &input.before {
            ensure!(
                before.len() <= 1_024 && !before.chars().any(char::is_control),
                "SSH 历史分页游标无效"
            );
        }
        let _permit = self.acquire_read_slot()?;
        let helper = self.helper()?;
        let host = resolve_host(&home, &input.host_id).await?;
        let remote = Remote::ssh(&host.alias, helper)?;
        let page = tokio::time::timeout(
            REMOTE_HISTORY_TIMEOUT,
            remote.history_page(input.thread, input.before, input.limit),
        )
        .await
        .context("SSH 历史读取超时")??;
        ensure!(page.session.id == input.thread, "SSH 返回了不同会话的历史");
        let mut page = serde_json::to_value(page)?;
        page["hostId"] = json!(input.host_id);
        page["session"]["hostId"] = json!(input.host_id);
        Ok(page)
    }

    pub async fn wsl_sessions(&self, target: WslTarget, value: Value) -> Result<Value> {
        let input: WslSessionsRequest =
            serde_json::from_value(value).context("WSL 会话列表请求无效")?;
        validate_wsl_host_id(&input.host_id)?;
        validate_wsl_target(&target, &input.host_id)?;
        ensure!(
            input.query.chars().count() <= 200 && !input.query.chars().any(char::is_control),
            "WSL 会话查询无效"
        );
        let _permit = self.acquire_read_slot()?;
        let factory = SshRemoteLibraryFactory::from_artifact(self.helper()?.clone());
        let library = factory
            .open_wsl(&target.distribution, &target.user, &target.codex_home)
            .context("WSL x64 helper target is unavailable")?;
        ensure_wsl_distribution_running(&target.distribution).await?;
        let page = tokio::time::timeout(
            WSL_READ_TIMEOUT,
            library.list(Search {
                query: input.query,
                offset: input.offset,
                archived: false,
                source: None,
            }),
        )
        .await
        .context("WSL 会话列表读取超时")?
        .map_err(|_| anyhow::anyhow!("WSL 会话列表读取失败"))?;
        ensure!(page.sessions.len() <= 100, "WSL 会话列表超过安全上限");
        let mut session_ids = std::collections::HashSet::with_capacity(page.sessions.len());
        ensure!(
            page.sessions
                .iter()
                .all(|session| { !session.id.is_nil() && session_ids.insert(session.id) }),
            "WSL 会话列表身份无效"
        );
        let mut page = serde_json::to_value(page)?;
        page["hostId"] = json!(input.host_id);
        if let Some(sessions) = page["sessions"].as_array_mut() {
            for session in sessions {
                session["hostId"] = json!(input.host_id);
            }
        }
        Ok(page)
    }

    pub async fn wsl_history_page(&self, target: WslTarget, value: Value) -> Result<Value> {
        let input: WslHistoryRequest =
            serde_json::from_value(value).context("WSL 历史读取请求无效")?;
        validate_wsl_host_id(&input.host_id)?;
        validate_wsl_target(&target, &input.host_id)?;
        ensure!(!input.thread.is_nil(), "WSL 会话标识无效");
        ensure!((1..=100).contains(&input.limit), "WSL 历史页大小无效");
        if let Some(before) = &input.before {
            ensure!(
                before.len() <= 1_024 && !before.chars().any(char::is_control),
                "WSL 历史分页游标无效"
            );
        }
        let _permit = self.acquire_read_slot()?;
        let factory = SshRemoteLibraryFactory::from_artifact(self.helper()?.clone());
        let library = factory
            .open_wsl(&target.distribution, &target.user, &target.codex_home)
            .context("WSL x64 helper target is unavailable")?;
        ensure_wsl_distribution_running(&target.distribution).await?;
        let page = tokio::time::timeout(
            WSL_HISTORY_TIMEOUT,
            library.history_page(input.thread, input.before, input.limit),
        )
        .await
        .context("WSL 历史读取超时")?
        .map_err(|_| anyhow::anyhow!("WSL 历史读取失败"))?;
        ensure!(page.session.id == input.thread, "WSL 返回了不同会话的历史");
        ensure!(page.rows.len() <= 100, "WSL 历史页超过安全上限");
        let mut page = serde_json::to_value(page)?;
        page["hostId"] = json!(input.host_id);
        page["session"]["hostId"] = json!(input.host_id);
        Ok(page)
    }

    pub async fn wsl_observe(&self, target: WslTarget, value: Value) -> Result<Value> {
        let input: WslObserveRequest =
            serde_json::from_value(value).context("WSL 状态读取请求无效")?;
        validate_wsl_host_id(&input.host_id)?;
        validate_wsl_target(&target, &input.host_id)?;
        ensure!(!input.thread.is_nil(), "WSL 会话标识无效");
        let _permit = self.acquire_read_slot()?;
        let helper = self.helper()?;
        let factory = SshRemoteLibraryFactory::from_artifact(helper.clone());
        let library = factory
            .open_wsl(&target.distribution, &target.user, &target.codex_home)
            .context("WSL x64 helper target is unavailable")?;
        ensure_wsl_distribution_running(&target.distribution).await?;
        let observation = tokio::time::timeout(WSL_READ_TIMEOUT, library.observe(input.thread))
            .await
            .context("WSL 会话状态读取超时")?
            .map_err(|_| anyhow::anyhow!("WSL 会话状态读取失败"))?;
        ensure!(
            observation
                .thread_id
                .is_none_or(|thread| thread == input.thread),
            "WSL 返回了不同会话的状态"
        );
        ensure!(
            observation.owner_verified == observation.loaded.then_some(false),
            "WSL 观察响应包含不可信的所有者声明"
        );
        let active_turn_id =
            if observation.loaded && observation.status.as_deref() == Some("active") {
                ensure_wsl_distribution_running(&target.distribution).await?;
                tokio::time::timeout(WSL_READ_TIMEOUT, library.active_turn_id(input.thread))
                    .await
                    .context("WSL 活动回合读取超时")?
                    .context("WSL 活动回合读取失败")?
            } else {
                None
            };
        if let Some(turn) = &active_turn_id {
            validate_wsl_turn(turn)?;
            ensure!(
                observation.loaded && observation.status.as_deref() == Some("active"),
                "WSL 活动回合状态不一致"
            );
        }
        let can_send = observation.loaded && observation.status.as_deref() == Some("idle");
        Ok(json!({
            "hostId":input.host_id,
            "thread":input.thread,
            "loaded":observation.loaded,
            "reason":observation.reason,
            "status":observation.status,
            "activeTurnId":active_turn_id,
            "canSend":can_send,
            "canStop":observation.loaded
                && observation.status.as_deref() == Some("active")
                && active_turn_id.is_some(),
        }))
    }

    pub async fn wsl_stop(&self, target: WslTarget, value: Value) -> Result<Value> {
        let input: WslStopRequest = serde_json::from_value(value).context("WSL 停止请求无效")?;
        validate_wsl_host_id(&input.host_id)?;
        validate_wsl_target(&target, &input.host_id)?;
        ensure!(!input.thread.is_nil(), "WSL 会话标识无效");
        ensure!(!input.request.is_nil(), "WSL 停止请求标识无效");
        validate_wsl_turn(&input.turn)?;
        let _permit = self
            .wsl_write_slots
            .clone()
            .try_acquire_owned()
            .context("WSL 停止并发队列已满")?;
        let helper = self.helper()?;
        let factory = SshRemoteLibraryFactory::from_artifact(helper.clone());
        let writer = factory
            .open_wsl_writer(&target.distribution, &target.user, &target.codex_home)
            .context("WSL x64 helper target is unavailable")?;
        ensure_wsl_distribution_running(&target.distribution).await?;
        let delivery = tokio::time::timeout(
            WSL_STOP_TIMEOUT,
            writer.stop(input.thread, input.turn, input.request),
        )
        .await
        .context("WSL 停止结果未确认；请重新读取状态，不会自动重试")?
        .map_err(|_| anyhow::anyhow!("WSL 停止结果未确认；请重新读取状态，不会自动重试"))?;
        Ok(json!({
            "hostId":input.host_id,
            "thread":input.thread,
            "requestId":input.request,
            "delivery":delivery,
        }))
    }

    pub async fn wsl_send_text(&self, target: WslTarget, value: Value) -> Result<Value> {
        let input: WslSendRequest = serde_json::from_value(value).context("WSL 发送请求无效")?;
        validate_wsl_host_id(&input.host_id)?;
        validate_wsl_target(&target, &input.host_id)?;
        ensure!(!input.thread.is_nil(), "WSL 会话标识无效");
        ensure!(!input.request.is_nil(), "WSL 发送请求标识无效");
        ensure!(
            !input.text.trim().is_empty()
                && input.text.len() <= 30 * 1024
                && !input.text.chars().any(|character| {
                    character.is_control() && !matches!(character, '\n' | '\t')
                }),
            "WSL 消息内容无效"
        );
        let _permit = self
            .wsl_write_slots
            .clone()
            .try_acquire_owned()
            .context("WSL 写入并发队列已满")?;
        let helper = self.helper()?;
        let factory = SshRemoteLibraryFactory::from_artifact(helper.clone());
        let writer = factory
            .open_wsl_writer(&target.distribution, &target.user, &target.codex_home)
            .context("WSL x64 helper target is unavailable")?;
        ensure_wsl_distribution_running(&target.distribution).await?;
        let delivery = tokio::time::timeout(
            WSL_STOP_TIMEOUT,
            writer.send_text(input.thread, input.request, input.text),
        )
        .await
        .context("WSL 发送结果未确认；请核对同一请求，不会自动重试")??;
        Ok(json!({
            "hostId":input.host_id,
            "thread":input.thread,
            "requestId":input.request,
            "delivery":delivery,
        }))
    }

    pub async fn observe(&self, home: PathBuf, value: Value) -> Result<Value> {
        let input: RemoteObserveRequest =
            serde_json::from_value(value).context("SSH 状态读取请求无效")?;
        validate_host_id(&input.host_id)?;
        ensure!(!input.thread.is_nil(), "SSH 会话标识无效");
        let _permit = self.acquire_read_slot()?;
        let helper = self.helper()?;
        let host = resolve_host(&home, &input.host_id).await?;
        let remote = Remote::ssh(&host.alias, helper)?;
        let observation = tokio::time::timeout(REMOTE_READ_TIMEOUT, remote.observe(input.thread))
            .await
            .context("SSH 会话状态读取超时")??;
        ensure!(
            observation
                .thread_id
                .is_none_or(|thread| thread == input.thread),
            "SSH 返回了不同会话的状态"
        );
        let active_turn = if observation.loaded && observation.status.as_deref() == Some("active") {
            ensure!(
                resolve_host(&home, &input.host_id).await? == host,
                "SSH 主机登记已变化"
            );
            tokio::time::timeout(REMOTE_READ_TIMEOUT, remote.active_turn_id(input.thread))
                .await
                .context("SSH 活动回合读取超时")??
        } else {
            None
        };
        ensure!(
            resolve_host(&home, &input.host_id).await? == host,
            "SSH 主机登记已变化"
        );
        Ok(json!({"hostId":input.host_id,"observation":observation,"activeTurnId":active_turn}))
    }

    pub async fn ssh_stop(&self, home: PathBuf, value: Value) -> Result<Value> {
        let input: RemoteStopRequest = serde_json::from_value(value).context("SSH 停止请求无效")?;
        validate_host_id(&input.host_id)?;
        ensure!(!input.thread.is_nil(), "SSH 会话标识无效");
        ensure!(!input.request.is_nil(), "SSH 停止请求标识无效");
        validate_ssh_turn(&input.turn)?;
        let _permit = self
            .ssh_write_slots
            .clone()
            .try_acquire_owned()
            .context("SSH 停止并发队列已满")?;
        let helper = self.helper()?;
        let host = resolve_host(&home, &input.host_id).await?;
        let remote = Remote::ssh(&host.alias, helper)?;
        let delivery = tokio::time::timeout(
            SSH_WRITE_TIMEOUT,
            remote.stop(input.thread, input.turn, input.request),
        )
        .await
        .context("SSH 停止结果未确认；请重新读取状态，不会自动重试")?
        .map_err(|_| anyhow::anyhow!("SSH 停止结果未确认；请重新读取状态，不会自动重试"))?;
        Ok(json!({
            "hostId":input.host_id,
            "thread":input.thread,
            "requestId":input.request,
            "delivery":delivery,
        }))
    }

    pub async fn ssh_send_text(&self, home: PathBuf, value: Value) -> Result<Value> {
        let input: RemoteSendRequest = serde_json::from_value(value).context("SSH 发送请求无效")?;
        validate_host_id(&input.host_id)?;
        ensure!(!input.thread.is_nil(), "SSH 会话标识无效");
        ensure!(!input.request.is_nil(), "SSH 发送请求标识无效");
        ensure!(
            !input.text.trim().is_empty()
                && input.text.len() <= 30 * 1024
                && !input.text.chars().any(|character| {
                    character.is_control() && !matches!(character, '\n' | '\t')
                }),
            "SSH 消息内容无效"
        );
        let _permit = self
            .ssh_write_slots
            .clone()
            .try_acquire_owned()
            .context("SSH 写入并发队列已满")?;
        let helper = self.helper()?;
        let host = resolve_host(&home, &input.host_id).await?;
        let remote = Remote::ssh(&host.alias, helper)?;
        let delivery = tokio::time::timeout(
            SSH_WRITE_TIMEOUT,
            remote.send_text(input.thread, input.request, input.text),
        )
        .await
        .context("SSH 发送结果未确认；请核对同一请求，不会自动重试")?
        .map_err(|_| anyhow::anyhow!("SSH 发送结果未确认；请核对同一请求，不会自动重试"))?;
        Ok(json!({
            "hostId":input.host_id,
            "thread":input.thread,
            "requestId":input.request,
            "delivery":delivery,
        }))
    }

    pub async fn model_catalog(&self, home: PathBuf, value: Value) -> Result<Value> {
        let input: RemoteObserveRequest =
            serde_json::from_value(value).context("SSH 模型目录请求无效")?;
        validate_host_id(&input.host_id)?;
        ensure!(!input.thread.is_nil(), "SSH 会话标识无效");
        let _permit = self.acquire_read_slot()?;
        let helper = self.helper()?;
        let host = resolve_host(&home, &input.host_id).await?;
        let remote = Remote::ssh(&host.alias, helper)?;
        let catalog = tokio::time::timeout(REMOTE_READ_TIMEOUT, remote.models(input.thread))
            .await
            .context("SSH 模型目录读取超时")??;
        ensure!(catalog.kind == "models", "SSH 返回了非模型目录");
        ensure!(catalog.models.len() <= 500, "SSH 模型目录超过安全上限");
        let mut value = serde_json::to_value(catalog)?;
        value["hostId"] = json!(input.host_id);
        value["thread"] = json!(input.thread);
        Ok(value)
    }

    pub async fn creation(&self, target: CreationTarget, input: CreationRequest) -> Result<Value> {
        let helper = self.helper()?;
        let write = matches!(input.query, CreationQuery::Create { .. });
        let _permit = if write {
            let slots = match &target {
                CreationTarget::Ssh(_) => &self.ssh_write_slots,
                CreationTarget::Wsl(_) => &self.wsl_write_slots,
            };
            slots
                .clone()
                .try_acquire_owned()
                .context("远端写入队列已满")?
        } else {
            self.acquire_read_slot()?
        };
        let id = input.host_id;
        let (remote, scope) =
            match target {
                CreationTarget::Ssh(home) => {
                    validate_host_id(&id)?;
                    let home = canonical_codex_home(&home)?;
                    let host = resolve_host(&home, &id).await?;
                    let scope = serde_json::to_vec(&("ssh", home, &id, &host.alias))?;
                    (Remote::ssh(&host.alias, helper)?, scope)
                }
                CreationTarget::Wsl(target) => {
                    validate_wsl_target(&target, &id)?;
                    let remote = SshRemoteLibraryFactory::from_artifact(helper.clone())
                        .wsl_target(&target.distribution, &target.user, &target.codex_home)?;
                    let scope = serde_json::to_vec(&(
                        "wsl",
                        &id,
                        &target.distribution,
                        &target.user,
                        &target.codex_home,
                    ))?;
                    ensure_wsl_distribution_running(&target.distribution).await?;
                    (remote, scope)
                }
            };
        let failure = if write {
            "远端创建结果未确认，请检查会话列表和同一请求回执"
        } else {
            "无法核验远端 CLI 项目或模型目录"
        };
        let reply = tokio::time::timeout(
            Duration::from_secs(140),
            remote.creation(Sha256::digest(scope).into(), input.query),
        )
        .await
        .context(failure)?
        .map_err(|_| anyhow::anyhow!(failure))?;
        let mut response = match reply {
            CreationReply::Projects { projects } => json!({"projects":projects}),
            CreationReply::Models { catalog, identity } => {
                ensure!(catalog.models.len() <= 500, "远端模型目录超过安全上限");
                let mut result = serde_json::to_value(catalog)?;
                result["cache"] = json!({"identity":identity,"state":"fresh"});
                result["capabilities"] =
                    json!({"models":true,"manualModels":true,"manualEffort":true});
                result
            }
            CreationReply::Created {
                request,
                thread,
                replayed,
            } => json!({"requestId":request,"thread":thread,"replayed":replayed}),
        };
        response["hostId"] = json!(id);
        Ok(response)
    }

    pub async fn prepare_install(
        &self,
        home: PathBuf,
        value: Value,
    ) -> Result<PendingInstallConfirmation> {
        let input: RemoteInstallRequest =
            serde_json::from_value(value).context("SSH helper 部署请求无效")?;
        validate_host_id(&input.host_id)?;
        let guard = self.acquire_install_lock()?;
        let helper = self.helper()?;
        let home = canonical_codex_home(&home)?;
        let host = resolve_host(&home, &input.host_id).await?;
        Ok(PendingInstallConfirmation {
            _guard: guard,
            target: helper.target(),
            home,
            host,
            helper_version: helper.version().to_owned(),
            helper_digest: helper.digest().to_owned(),
            expires_at: Instant::now() + INSTALL_CONFIRMATION_TTL,
        })
    }

    pub async fn install_helper(
        &self,
        home: PathBuf,
        pending: PendingInstallConfirmation,
    ) -> Result<Value> {
        let helper = self.helper()?;
        let home = canonical_codex_home(&home)?;
        let host = resolve_host(&home, &pending.host.host_id).await?;
        ensure!(
            pending.matches(
                &home,
                &host,
                helper.version(),
                helper.digest(),
                Instant::now()
            ),
            "SSH HostId、目标或 helper 已在原生确认后变化，请重新确认"
        );
        let outcome = install_ssh_helper(&host.alias, helper).await?;
        Ok(json!({
            "hostId":host.host_id,
            "status":match outcome {
                HelperInstallOutcome::Installed => "installed",
                HelperInstallOutcome::Reused => "reused",
            },
            "version":helper.version(),
            "sha256":helper.digest(),
            "verified":true,
        }))
    }
}

async fn resolve_host(home: &Path, host_id: &str) -> Result<ManagedSshHost> {
    let hosts = Codex::new(home.to_path_buf()).remote_hosts().await?;
    select_host(&hosts, host_id)
}

fn canonical_codex_home(home: &Path) -> Result<PathBuf> {
    ensure!(home.is_absolute(), "Codex home 必须是绝对路径");
    let canonical = home.canonicalize().context("无法核验当前 Codex home")?;
    ensure!(canonical.is_dir(), "Codex home 不是目录");
    Ok(canonical)
}

fn install_confirmation_prompt(
    host: &ManagedSshHost,
    target: HelperTarget,
    version: &str,
    digest: &str,
) -> String {
    format!(
        "目标：{}\nSSH alias：{}\nHostId：{}\nHelper：{} {} v{}\nSHA-256：{}\n目录：~/.cache/codex-mobile-bridge/{}-{}\n\n同意使用当前已核验 SSH host key 的连接，在目标用户私有目录创建或复用此 helper？不使用 sudo，不创建常驻服务。",
        safe_confirmation_text(&host.display_name),
        safe_confirmation_text(&host.alias),
        safe_confirmation_text(&host.host_id),
        target.platform(),
        target.architecture(),
        version,
        digest,
        version,
        digest,
    )
}

fn validate_host_id(host_id: &str) -> Result<()> {
    ensure!(
        !host_id.is_empty()
            && host_id.trim() == host_id
            && host_id.len() <= 256
            && !host_id.chars().any(char::is_control),
        "SSH HostId 无效"
    );
    Ok(())
}

fn validate_wsl_host_id(host_id: &str) -> Result<()> {
    ensure!(
        host_id.len() == 36
            && host_id.starts_with("wsl:")
            && host_id[4..]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "WSL HostId 无效"
    );
    Ok(())
}

fn validate_wsl_target(target: &WslTarget, requested_host_id: &str) -> Result<()> {
    validate_wsl_host_id(requested_host_id)?;
    ensure!(target.enabled, "WSL 目标未启用");
    ensure!(
        target.id == requested_host_id,
        "WSL HostId 与登记目标不一致"
    );
    Ok(())
}

fn validate_ssh_turn(turn: &str) -> Result<()> {
    ensure!(
        !turn.trim().is_empty() && turn.len() <= 256 && !turn.chars().any(char::is_control),
        "SSH 活动回合标识无效"
    );
    Ok(())
}

fn validate_wsl_turn(turn: &str) -> Result<()> {
    ensure!(
        !turn.trim().is_empty() && turn.len() <= 256 && !turn.chars().any(char::is_control),
        "WSL 活动回合标识无效"
    );
    Ok(())
}

#[cfg(any(windows, test))]
fn validate_running_wsl_distribution(target: &str, running: &[String]) -> Result<()> {
    ensure!(
        running.iter().any(|distribution| distribution == target),
        "WSL 发行版未运行或状态暂不可用"
    );
    Ok(())
}

async fn ensure_wsl_distribution_running(target: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let running = bridge_platform::running_distributions()
            .await
            .map_err(|_| anyhow::anyhow!("WSL 发行版未运行或状态暂不可用"))?;
        validate_running_wsl_distribution(target, &running)
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        anyhow::bail!("WSL Codex 读取仅支持 Windows x64")
    }
}

fn select_host(hosts: &[ManagedSshHost], host_id: &str) -> Result<ManagedSshHost> {
    validate_host_id(host_id)?;
    let mut matches = hosts.iter().filter(|host| host.host_id == host_id);
    let host = matches
        .next()
        .context("SSH HostId 未在当前 Codex home 登记")?;
    ensure!(matches.next().is_none(), "SSH HostId 登记不唯一");
    Ok(host.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access_without_helper() -> RemoteAccess {
        RemoteAccess::unavailable()
    }

    #[tokio::test]
    async fn install_request_rejects_browser_confirmation_flags() {
        let error = access_without_helper()
            .prepare_install(
                PathBuf::from("relative-home"),
                json!({"hostId":"remote:test","confirmed":true}),
            )
            .await
            .expect_err("confirmation is owned by a native dialog, not a browser field");
        assert!(error.to_string().contains("部署请求无效"));
    }

    #[tokio::test]
    async fn remote_commands_reject_alias_paths_and_unexpected_fields() {
        let access = access_without_helper();
        for value in [
            json!({"hostId":"remote:test","alias":"user@host","query":""}),
            json!({"hostId":"remote:test","cwd":"/other","query":""}),
            json!({"hostId":"remote:test","command":"ssh"}),
        ] {
            assert!(
                access
                    .list_sessions(PathBuf::from("/tmp/codex"), value)
                    .await
                    .is_err()
            );
        }
        assert!(
            access
                .model_catalog(
                    PathBuf::from("/tmp/codex"),
                    json!({"hostId":"remote:test","thread":Uuid::new_v4(),"alias":"user@host"}),
                )
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn remote_reads_fail_fast_after_the_bounded_queue_is_full() {
        let access = access_without_helper();
        let _permits = access
            .read_slots
            .clone()
            .acquire_many_owned(MAX_CONCURRENT_SSH_READS as u32)
            .await
            .unwrap();
        let error = access
            .list_sessions(
                PathBuf::from("/tmp/codex"),
                json!({"hostId":"remote:test","query":""}),
            )
            .await
            .expect_err("bounded remote reads must not queue without limit");
        assert!(error.to_string().contains("SSH 读取并发队列已满"));
    }

    #[tokio::test]
    async fn remote_commands_fail_closed_when_packaged_helper_is_missing() {
        let error = access_without_helper()
            .list_sessions(
                PathBuf::from("/tmp/codex"),
                json!({"hostId":"remote:test","query":""}),
            )
            .await
            .expect_err("missing helper must not fall back to Python or a local session");
        assert!(error.to_string().contains("没有可核验的远端助手"));
    }

    #[test]
    fn host_ids_reject_ambiguous_or_injected_values() {
        for host_id in ["", " remote:test", "remote:test\n"] {
            assert!(validate_host_id(host_id).is_err());
        }
        assert!(validate_host_id("remote:valid").is_ok());
    }

    #[test]
    fn wsl_host_ids_are_exact_lowercase_registry_ids() {
        assert!(validate_wsl_host_id(&format!("wsl:{}", "a".repeat(32))).is_ok());
        for host_id in [
            "wsl:short",
            "wsl:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "wsl:00000000000000000000000000000000:extra",
            "wsl:0000000000000000000000000000000g",
        ] {
            assert!(validate_wsl_host_id(host_id).is_err());
        }
    }

    #[test]
    fn wsl_target_and_running_distribution_checks_use_exact_identity() {
        let target = WslTarget {
            id: format!("wsl:{}", "b".repeat(32)),
            distribution: "Ubuntu-24.04".into(),
            user: "alice".into(),
            codex_home: "/home/alice/.codex".into(),
            label: "Dev".into(),
            enabled: true,
        };
        assert!(validate_wsl_target(&target, &target.id).is_ok());
        assert!(validate_wsl_target(&target, &format!("wsl:{}", "c".repeat(32))).is_err());
        let mut disabled = target.clone();
        disabled.enabled = false;
        assert!(validate_wsl_target(&disabled, &disabled.id).is_err());
        assert!(
            validate_running_wsl_distribution("Ubuntu-24.04", &["Ubuntu-24.04".into()]).is_ok()
        );
        assert!(validate_running_wsl_distribution("Ubuntu", &["Ubuntu-24.04".into()]).is_err());
    }

    #[tokio::test]
    async fn wsl_remote_reads_reject_aliases_and_unknown_request_fields() {
        let access = access_without_helper();
        let target = WslTarget {
            id: format!("wsl:{}", "d".repeat(32)),
            distribution: "Ubuntu-24.04".into(),
            user: "alice".into(),
            codex_home: "/home/alice/.codex".into(),
            label: "Dev".into(),
            enabled: true,
        };
        for value in [
            json!({"hostId":target.id,"alias":"alice@host","query":""}),
            json!({"hostId":target.id,"distribution":"Other","query":""}),
            json!({"hostId":target.id,"query":"","offset":0,"cwd":"/tmp"}),
        ] {
            assert!(access.wsl_sessions(target.clone(), value).await.is_err());
        }
        let thread = Uuid::new_v4();
        for value in [
            json!({"hostId":target.id,"thread":thread,"before":null,"limit":20,"user":"root"}),
            json!({"hostId":target.id,"thread":thread,"before":"bad\ncursor","limit":20}),
            json!({"hostId":target.id,"thread":Uuid::nil(),"before":null,"limit":20}),
        ] {
            assert!(
                access
                    .wsl_history_page(target.clone(), value)
                    .await
                    .is_err()
            );
        }
        let error = access
            .wsl_sessions(
                target.clone(),
                json!({"hostId":target.id,"query":"","offset":0}),
            )
            .await
            .expect_err("WSL list must not fall back when the pinned helper is missing");
        assert!(error.to_string().contains("没有可核验的远端助手"));
        let error = access
            .wsl_history_page(target, json!({"hostId":format!("wsl:{}", "d".repeat(32)),"thread":thread,"before":null,"limit":20}))
            .await
            .expect_err("WSL history must not fall back when the pinned helper is missing");
        assert!(error.to_string().contains("没有可核验的远端助手"));
    }

    #[tokio::test]
    async fn wsl_observe_and_stop_are_host_scoped_and_fail_closed_without_the_pinned_helper() {
        let access = access_without_helper();
        let target = WslTarget {
            id: format!("wsl:{}", "e".repeat(32)),
            distribution: "Ubuntu-24.04".into(),
            user: "alice".into(),
            codex_home: "/home/alice/.codex".into(),
            label: "Dev".into(),
            enabled: true,
        };
        let thread = Uuid::new_v4();
        for value in [
            json!({"hostId":target.id,"thread":thread,"distribution":"Other"}),
            json!({"hostId":target.id,"thread":Uuid::nil()}),
        ] {
            assert!(access.wsl_observe(target.clone(), value).await.is_err());
        }
        let error = access
            .wsl_observe(target.clone(), json!({"hostId":target.id,"thread":thread}))
            .await
            .expect_err("WSL observation must not fall back when the pinned helper is missing");
        assert!(error.to_string().contains("没有可核验的远端助手"));

        let request = Uuid::new_v4();
        for value in [
            json!({"hostId":target.id,"thread":thread,"turn":"turn-one","request":request,"command":"kill"}),
            json!({"hostId":target.id,"thread":thread,"turn":"","request":request}),
            json!({"hostId":target.id,"thread":thread,"turn":"turn-one","request":Uuid::nil()}),
        ] {
            assert!(access.wsl_stop(target.clone(), value).await.is_err());
        }
        let error = access
            .wsl_stop(
                target.clone(),
                json!({"hostId":format!("wsl:{}", "e".repeat(32)),"thread":thread,"turn":"turn-one","request":request}),
            )
            .await
            .expect_err("WSL stop must not fall back when the pinned helper is missing");
        assert!(error.to_string().contains("没有可核验的远端助手"));

        for value in [
            json!({"hostId":target.id,"thread":thread,"request":request,"text":"hello","command":"shell"}),
            json!({"hostId":target.id,"thread":Uuid::nil(),"request":request,"text":"hello"}),
            json!({"hostId":target.id,"thread":thread,"request":Uuid::nil(),"text":"hello"}),
            json!({"hostId":target.id,"thread":thread,"request":request,"text":"   "}),
        ] {
            assert!(access.wsl_send_text(target.clone(), value).await.is_err());
        }
        let error = access
            .wsl_send_text(
                target.clone(),
                json!({"hostId":target.id,"thread":thread,"request":request,"text":"hello"}),
            )
            .await
            .expect_err("WSL send must not fall back when the pinned helper is missing");
        assert!(error.to_string().contains("没有可核验的远端助手"));
    }

    #[tokio::test]
    async fn wsl_stop_write_queue_is_bounded_and_fails_before_dispatch() {
        let access = access_without_helper();
        let _permits = access
            .wsl_write_slots
            .clone()
            .acquire_many_owned(MAX_CONCURRENT_WSL_WRITES as u32)
            .await
            .unwrap();
        let target = WslTarget {
            id: format!("wsl:{}", "f".repeat(32)),
            distribution: "Ubuntu-24.04".into(),
            user: "alice".into(),
            codex_home: "/home/alice/.codex".into(),
            label: "Dev".into(),
            enabled: true,
        };
        let error = access
            .wsl_stop(
                target.clone(),
                json!({"hostId":target.id,"thread":Uuid::new_v4(),"turn":"turn-one","request":Uuid::new_v4()}),
            )
            .await
            .expect_err("the bounded writer queue must fail before opening a helper");
        assert!(error.to_string().contains("WSL 停止并发队列已满"));
    }

    #[tokio::test]
    async fn wsl_send_write_queue_is_bounded_and_fails_before_dispatch() {
        let access = access_without_helper();
        let _permits = access
            .wsl_write_slots
            .clone()
            .acquire_many_owned(MAX_CONCURRENT_WSL_WRITES as u32)
            .await
            .unwrap();
        let target = WslTarget {
            id: format!("wsl:{}", "f".repeat(32)),
            distribution: "Ubuntu-24.04".into(),
            user: "alice".into(),
            codex_home: "/home/alice/.codex".into(),
            label: "Dev".into(),
            enabled: true,
        };
        let error = access
            .wsl_send_text(
                target.clone(),
                json!({"hostId":target.id,"thread":Uuid::new_v4(),"request":Uuid::new_v4(),"text":"hello"}),
            )
            .await
            .expect_err("the bounded writer queue must fail before opening a helper");
        assert!(error.to_string().contains("WSL 写入并发队列已满"));
    }

    #[tokio::test]
    async fn ssh_writes_reject_aliases_unknown_fields_invalid_ids_and_text() {
        let access = access_without_helper();
        let thread = Uuid::new_v4();
        let request = Uuid::new_v4();
        for value in [
            json!({"hostId":"remote:test","thread":thread,"turn":"turn-one","request":request,"alias":"user@host"}),
            json!({"hostId":"remote:test","thread":Uuid::nil(),"turn":"turn-one","request":request}),
            json!({"hostId":"remote:test","thread":thread,"turn":"\n","request":request}),
            json!({"hostId":"remote:test","thread":thread,"turn":"turn-one","request":Uuid::nil()}),
        ] {
            assert!(
                access
                    .ssh_stop(PathBuf::from("/tmp/codex"), value)
                    .await
                    .is_err()
            );
        }
        for value in [
            json!({"hostId":"remote:test","thread":thread,"request":request,"text":"hello","command":"ssh"}),
            json!({"hostId":"remote:test","thread":Uuid::nil(),"request":request,"text":"hello"}),
            json!({"hostId":"remote:test","thread":thread,"request":Uuid::nil(),"text":"hello"}),
            json!({"hostId":"remote:test","thread":thread,"request":request,"text":"  "}),
            json!({"hostId":"remote:test","thread":thread,"request":request,"text":"hello\u{0007}"}),
        ] {
            assert!(
                access
                    .ssh_send_text(PathBuf::from("/tmp/codex"), value)
                    .await
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn ssh_writes_fail_closed_when_the_pinned_helper_is_missing() {
        let access = access_without_helper();
        let thread = Uuid::new_v4();
        let request = Uuid::new_v4();
        let stop = access
            .ssh_stop(
                PathBuf::from("/tmp/codex"),
                json!({"hostId":"remote:test","thread":thread,"turn":"turn-one","request":request}),
            )
            .await
            .expect_err("SSH stop must not fall back when its pinned helper is missing");
        let send = access
            .ssh_send_text(
                PathBuf::from("/tmp/codex"),
                json!({"hostId":"remote:test","thread":thread,"request":request,"text":"hello"}),
            )
            .await
            .expect_err("SSH send must not fall back when its pinned helper is missing");
        assert!(stop.to_string().contains("没有可核验的远端助手"));
        assert!(send.to_string().contains("没有可核验的远端助手"));
    }

    #[tokio::test]
    async fn ssh_write_queue_is_bounded_before_dispatch() {
        let access = access_without_helper();
        let _permit = access
            .ssh_write_slots
            .clone()
            .acquire_many_owned(MAX_CONCURRENT_SSH_WRITES as u32)
            .await
            .unwrap();
        let thread = Uuid::new_v4();
        let request = Uuid::new_v4();
        let stop = access
            .ssh_stop(
                PathBuf::from("/tmp/codex"),
                json!({"hostId":"remote:test","thread":thread,"turn":"turn-one","request":request}),
            )
            .await
            .expect_err("the bounded stop queue must fail before opening SSH");
        let send = access
            .ssh_send_text(
                PathBuf::from("/tmp/codex"),
                json!({"hostId":"remote:test","thread":thread,"request":request,"text":"hello"}),
            )
            .await
            .expect_err("the bounded send queue must fail before opening SSH");
        assert!(stop.to_string().contains("SSH 停止并发队列已满"));
        assert!(send.to_string().contains("SSH 写入并发队列已满"));
    }

    #[test]
    fn no_helper_summary_exposes_filesystem_paths() {
        let summary = access_without_helper().helper_summary();
        assert_eq!(summary["available"], false);
        assert!(summary.get("path").is_none());
    }

    #[test]
    fn resolve_host_uses_exact_host_ids_and_rejects_unknown_targets() {
        let hosts = [
            ManagedSshHost {
                host_id: "remote:first".into(),
                alias: "first.example".into(),
                display_name: "First".into(),
            },
            ManagedSshHost {
                host_id: "remote:second".into(),
                alias: "second.example".into(),
                display_name: "Second".into(),
            },
        ];
        let selected = select_host(&hosts, "remote:second").unwrap();
        assert_eq!(selected.alias, "second.example");
        assert!(select_host(&hosts, "remote:missing").is_err());
        assert!(select_host(&hosts, "second.example").is_err());
    }

    #[test]
    fn install_confirmation_rejects_a_host_mapping_changed_after_prompt() {
        let confirmed_host = ManagedSshHost {
            host_id: "remote:build".into(),
            alias: "build.example".into(),
            display_name: "Build host".into(),
        };
        let remapped_host = ManagedSshHost {
            host_id: "remote:build".into(),
            alias: "production.example".into(),
            display_name: "Production host".into(),
        };
        let now = Instant::now();
        let pending = PendingInstallConfirmation {
            _guard: access_without_helper().acquire_install_lock().unwrap(),
            target: HelperTarget::LinuxX64,
            home: PathBuf::from("/codex-home"),
            host: confirmed_host.clone(),
            helper_version: "0.1.0".into(),
            helper_digest: "a".repeat(64),
            expires_at: now + INSTALL_CONFIRMATION_TTL,
        };

        assert!(pending.matches(
            Path::new("/codex-home"),
            &confirmed_host,
            "0.1.0",
            &"a".repeat(64),
            now,
        ));
        assert!(!pending.matches(
            Path::new("/codex-home"),
            &remapped_host,
            "0.1.0",
            &"a".repeat(64),
            now,
        ));
        assert!(!pending.matches(
            Path::new("/another-codex-home"),
            &confirmed_host,
            "0.1.0",
            &"a".repeat(64),
            now,
        ));
        assert!(!pending.matches(
            Path::new("/codex-home"),
            &confirmed_host,
            "0.1.0",
            &"a".repeat(64),
            pending.expires_at
        ));
        assert!(!pending.matches(
            Path::new("/codex-home"),
            &confirmed_host,
            "0.1.0",
            &"b".repeat(64),
            now
        ));
        assert!(!pending.matches(
            Path::new("/codex-home"),
            &confirmed_host,
            "0.1.1",
            &"a".repeat(64),
            now
        ));
    }

    #[test]
    fn concurrent_native_prompts_cannot_replace_a_pending_host_snapshot() -> Result<()> {
        let access = access_without_helper();
        let guard = access.acquire_install_lock()?;
        assert!(access.acquire_install_lock().is_err());
        drop(guard);
        assert!(access.acquire_install_lock().is_ok());
        Ok(())
    }

    #[test]
    fn install_confirmation_escapes_bidi_controls_and_uses_real_line_breaks() {
        let host = ManagedSshHost {
            host_id: "remote:build\u{202E}".into(),
            alias: "build\u{2066}.example".into(),
            display_name: "Build\u{202E}production".into(),
        };

        let prompt =
            install_confirmation_prompt(&host, HelperTarget::MacosArm64, "0.1.0", &"a".repeat(64));
        assert!(prompt.contains("macos aarch64 v0.1.0"));

        assert!(prompt.contains(r"Build\u{202E}production"));
        assert!(prompt.contains(r"build\u{2066}.example"));
        assert!(prompt.contains(r"remote:build\u{202E}"));
        assert!(!prompt.contains('\u{202E}') && !prompt.contains('\u{2066}'));
        assert!(prompt.contains("\nSSH alias："));
        assert!(!prompt.contains(r"\nSSH alias："));
    }
}
