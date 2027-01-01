use crate::auth::{Auth, AuthDevicesCommand, Pairing};
use crate::creation::{CreationFactory, LocalCreationFactory};
use crate::terminals::TerminalManager;
use anyhow::{Context, Result, ensure};
use bridge_app::{
    Library, ModelCatalogReader, RemoteLibraryFactory, SkillCatalogReader,
    WslDistributionInventory, WslRemoteLibraryFactory, WslRemoteWriterFactory,
};
use bridge_codex::{Codex, LiveCodexThread};
use bridge_providers::ClaudeCliStore;
use bridge_storage::{
    AuthStateStore, Directory, DisplayPreferences, Journal, Profile, ProjectRegistry,
    TransferUsageStore, WslTargetRegistry,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, RwLock},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) struct Gateway {
    pub directory: Directory,
    pub profile: Profile,
    pub codex_enabled: Arc<AtomicBool>,
    pub profile_write_lock: Arc<Mutex<()>>,
    pub instance: Uuid,
    pub origin: String,
    pub local_management: bool,
    pub auth: Arc<Auth>,
    pub display_id: String,
    pub display: Arc<Mutex<DisplayPreferences>>,
    pub pins: bridge_app::SessionPins,
    pub session_display: Arc<bridge_app::DisplayMetadata>,
    pub native_projects: Arc<bridge_app::OrganizationCommands>,
    pub account_usage: Arc<bridge_codex::accounts::AccountUsageCache>,
    pub outlook: Arc<Mutex<crate::accounts::outlook::Outlook>>,
    pub library: Arc<dyn Library>,
    pub history_scans: crate::api::history_sync::Scans,
    pub codex_images: crate::api::codex_images::Images,
    pub remote_library_factory: Option<Arc<dyn RemoteLibraryFactory>>,
    pub wsl_remote_library_factory: Option<Arc<dyn WslRemoteLibraryFactory>>,
    pub wsl_remote_writer_factory: Option<Arc<dyn WslRemoteWriterFactory>>,
    pub wsl_inventory: Arc<dyn WslDistributionInventory>,
    pub wsl_targets: Arc<WslTargetRegistry>,
    pub remote_slots: Arc<tokio::sync::Semaphore>,
    pub download_slots: Arc<tokio::sync::Semaphore>,
    pub catalog_reader: Arc<dyn ModelCatalogReader>,
    pub skill_catalog_reader: Arc<dyn SkillCatalogReader>,
    pub codex: Arc<Codex>,
    pub claude: Arc<ClaudeCliStore>,
    pub claude_controls: crate::api::claude_control::Controls,
    pub zcode: Arc<crate::api::zcode::History>,
    pub antigravity: Arc<crate::api::antigravity::History>,
    pub antigravity_images: crate::api::antigravity::Images,
    pub antigravity_controls: crate::api::antigravity::Controls,
    pub deepseek: Arc<crate::api::deepseek::History>,
    pub deepseek_controls: crate::api::deepseek::Controls,
    pub deepseek_images: crate::api::deepseek::Images,
    pub receipts: Arc<Journal>,
    pub project_registry: Arc<ProjectRegistry>,
    pub cli_project_registry: Arc<ProjectRegistry>,
    pub profile_root: PathBuf,
    pub uploads: Arc<crate::uploads::UploadStore>,
    pub creation_factory: Arc<dyn CreationFactory>,
    pub creation_slots: Arc<tokio::sync::Semaphore>,
    pub live_sessions: Arc<RwLock<std::collections::HashMap<Uuid, Arc<LiveCodexThread>>>>,
    pub codex_predictions: crate::api::codex_prediction::Predictions,
    pub delete_locks: Arc<Mutex<std::collections::HashMap<Uuid, Arc<Mutex<()>>>>>,
    pub async_question_locks: Arc<Mutex<std::collections::HashMap<Uuid, Arc<Mutex<()>>>>>,
    pub resume_lock: Arc<Mutex<()>>,
    pub updates: Arc<crate::updates::Updates>,
    pub mobile_updates: Arc<crate::mobile_updates::MobileUpdates>,
    pub mobile_events: Arc<crate::mobile_events::MobileEvents>,
    pub notification_lock: Arc<Mutex<()>>,
    pub notification_wakeup: Arc<tokio::sync::Notify>,
    pub system_notifications: Arc<crate::notifications::system::Sources>,
    pub shutdown: CancellationToken,
    pub terminals: Arc<TerminalManager>,
    #[cfg(target_os = "linux")]
    pub harness: Arc<crate::harness::Panel>,
}

impl Gateway {
    pub(crate) fn secure_transport(&self) -> bool {
        self.origin.starts_with("https://")
    }

    pub(crate) async fn remove_stale_session(&self, live: &Arc<LiveCodexThread>) {
        let id = live.thread_id();
        let mut sessions = self.live_sessions.write().await;
        if sessions
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, live))
        {
            sessions.remove(&id);
            drop(sessions);
            self.updates.invalidate_session(id);
        }
    }

    pub(crate) async fn lock_async_question(
        &self,
        thread_id: Uuid,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.async_question_locks.lock().await;
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
            locks
                .entry(thread_id)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    pub(crate) async fn lock_delete(&self, thread_id: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.delete_locks.lock().await;
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
            locks
                .entry(thread_id)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    pub(crate) async fn set_codex_enabled(&self, enabled: bool) -> Result<()> {
        let _guard = self.profile_write_lock.lock().await;
        if self
            .codex_enabled
            .load(std::sync::atomic::Ordering::Acquire)
            == enabled
        {
            return Ok(());
        }
        let mut profile = self.directory.read()?;
        profile.codex_enabled = enabled;
        self.directory
            .save_runtime_profile(&profile)
            .context("无法保存本机 Codex 入口状态")?;
        self.codex_enabled
            .store(enabled, std::sync::atomic::Ordering::Release);
        if !enabled {
            self.codex_predictions.clear();
            self.terminals.stop_all(false).await;
        }
        self.codex_images.clear();
        self.mobile_events.notify_changed();
        self.updates.clients_changed();
        Ok(())
    }
}

struct PlatformWslDistributionInventory;

#[async_trait::async_trait]
impl WslDistributionInventory for PlatformWslDistributionInventory {
    fn supported(&self) -> bool {
        cfg!(windows)
    }

    async fn running_distributions(&self) -> Result<Vec<String>> {
        #[cfg(windows)]
        {
            bridge_platform::running_distributions()
                .await
                .context("WSL 状态暂未确认")
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("当前平台不支持 WSL")
        }
    }
}

pub struct RunningGateway {
    entries: Vec<Arc<Gateway>>,
    urls: Vec<String>,
    pub(crate) cloud_entry: Arc<Gateway>,
    shutdown: CancellationToken,
    task: Option<JoinHandle<Result<()>>>,
}

impl RunningGateway {
    pub async fn start(directory: &Directory) -> Result<Self> {
        Self::start_with_remote_library_factory(directory, None).await
    }

    pub async fn start_with_remote_library_factory(
        directory: &Directory,
        remote_library_factory: Option<Arc<dyn RemoteLibraryFactory>>,
    ) -> Result<Self> {
        Self::start_with_remote_library_factories(directory, remote_library_factory, None).await
    }

    pub async fn start_with_remote_library_factories(
        directory: &Directory,
        remote_library_factory: Option<Arc<dyn RemoteLibraryFactory>>,
        wsl_remote_library_factory: Option<Arc<dyn WslRemoteLibraryFactory>>,
    ) -> Result<Self> {
        Self::start_with_remote_factories(
            directory,
            remote_library_factory,
            wsl_remote_library_factory,
            None,
        )
        .await
    }

    pub async fn start_with_remote_factories(
        directory: &Directory,
        remote_library_factory: Option<Arc<dyn RemoteLibraryFactory>>,
        wsl_remote_library_factory: Option<Arc<dyn WslRemoteLibraryFactory>>,
        wsl_remote_writer_factory: Option<Arc<dyn WslRemoteWriterFactory>>,
    ) -> Result<Self> {
        let guard = directory.runtime_lock()?;
        let profile = directory.read().context("请先设置登录密码")?;
        let display = DisplayPreferences::open(directory)?;
        let display_revision = display.snapshot().revision;
        let display = Arc::new(Mutex::new(display));
        let pins = crate::api::pins::local(directory, &profile);
        let session_display = Arc::new(bridge_app::DisplayMetadata::new(directory.root()));
        let native_projects = Arc::new(bridge_app::OrganizationCommands::new(directory.root()));
        let account_usage = Arc::new(bridge_codex::accounts::AccountUsageCache::default());
        let outlook = Arc::new(Mutex::new(crate::accounts::outlook::Outlook::open(
            directory,
        )));
        let mut listeners = Vec::new();
        if profile.local_access {
            listeners.push(
                TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, profile.port))
                    .await
                    .context("无法监听本机地址，请检查端口是否已被占用")?,
            );
        }
        let mut port = listeners
            .first()
            .map(TcpListener::local_addr)
            .transpose()?
            .map_or(profile.port, |address| address.port());
        if profile.lan {
            for row in crate::lan_interfaces()? {
                if profile
                    .lan_interfaces
                    .as_ref()
                    .is_none_or(|selected| selected.contains(&row.id))
                {
                    let listener = TcpListener::bind((row.id, port)).await?;
                    if port == 0 {
                        port = listener.local_addr()?.port();
                    }
                    listeners.push(listener);
                }
            }
            ensure!(
                listeners.len() > usize::from(profile.local_access),
                "所选局域网入口不可用"
            );
        }
        let local_address = SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        let instance = Uuid::new_v4();
        // Issue every listener before publishing any of them. A failed bind or
        // certificate load must not leave a partial set of entry points alive.
        let lan = crate::lan::configure(directory, &listeners)?;
        let codex = Arc::new(Codex::new(profile.codex_home.clone()));
        let claude = Arc::new(ClaudeCliStore::from_environment());
        let binding = std::env::var_os("CMB_DSH_BINDING")
            .map(PathBuf::from)
            .unwrap_or_default();
        let deepseek = Arc::new(crate::api::deepseek::History::from_binding(
            &binding,
            profile.deepseek_history_identity.clone(),
        ));
        let antigravity = Arc::new(crate::api::antigravity::History::new(
            &std::env::home_dir().unwrap_or_default(),
            profile.antigravity_history_identity.clone(),
        ));
        let zcode = Arc::new(crate::api::zcode::History::new(
            &std::env::home_dir().unwrap_or_default(),
            profile.zcode_history_identity.clone(),
        ));
        let library: Arc<dyn Library> = codex.clone();
        let catalog_reader: Arc<dyn ModelCatalogReader> = codex.clone();
        let skill_catalog_reader: Arc<dyn SkillCatalogReader> = codex.clone();
        let receipts = Arc::new(Journal::open(directory)?);
        let project_registry = Arc::new(ProjectRegistry::open(directory)?);
        let cli_project_registry = Arc::new(ProjectRegistry::open_cli(directory)?);
        let uploads = Arc::new(crate::uploads::UploadStore::new(directory.root()));
        let wsl_targets = Arc::new(WslTargetRegistry::open(directory)?);
        let wsl_inventory: Arc<dyn WslDistributionInventory> =
            Arc::new(PlatformWslDistributionInventory);
        let codex_enabled = Arc::new(AtomicBool::new(profile.codex_enabled));
        let profile_write_lock = Arc::new(Mutex::new(()));
        let live_sessions = Arc::new(RwLock::new(std::collections::HashMap::new()));
        let delete_locks = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let async_question_locks = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let resume_lock = Arc::new(Mutex::new(()));
        let remote_slots = Arc::new(tokio::sync::Semaphore::new(4));
        let shutdown = CancellationToken::new();
        let terminals = Arc::new(TerminalManager::default());
        #[cfg(target_os = "linux")]
        let harness = Arc::new(crate::harness::Panel::default());
        let updates = crate::updates::Updates::new(
            codex.clone(),
            claude.clone(),
            zcode.clone(),
            antigravity.clone(),
            deepseek.clone(),
            shutdown.clone(),
            display_revision,
        );
        let mobile_updates =
            crate::mobile_updates::MobileUpdates::new(directory.root(), shutdown.clone());
        let mobile_events = crate::mobile_events::MobileEvents::new(directory.root());
        let notification_lock = Arc::new(Mutex::new(()));
        let notification_wakeup = Arc::new(tokio::sync::Notify::new());
        let system_notifications = Arc::new(crate::notifications::system::Sources::new(
            listeners
                .iter()
                .map(TcpListener::local_addr)
                .collect::<std::io::Result<Vec<_>>>()?,
        ));
        let transfer_usage = Arc::new(TransferUsageStore::open(directory)?);
        let auth = Arc::new(
            Auth::open(&profile, AuthStateStore::open(directory)?)?
                .with_lan(lan.public)
                .with_transfer_usage(transfer_usage),
        );
        let entry = |address: SocketAddr, local_management| {
            Arc::new(Gateway {
                directory: directory.clone(),
                origin: crate::lan::origin(address),
                local_management,
                instance,
                auth: auth.clone(),
                display_id: auth.gateway_id(),
                display: display.clone(),
                pins: pins.clone(),
                session_display: session_display.clone(),
                native_projects: native_projects.clone(),
                account_usage: account_usage.clone(),
                outlook: outlook.clone(),
                library: library.clone(),
                history_scans: Default::default(),
                codex_images: Default::default(),
                remote_library_factory: remote_library_factory.clone(),
                wsl_remote_library_factory: wsl_remote_library_factory.clone(),
                wsl_remote_writer_factory: wsl_remote_writer_factory.clone(),
                wsl_inventory: wsl_inventory.clone(),
                wsl_targets: wsl_targets.clone(),
                remote_slots: remote_slots.clone(),
                download_slots: Arc::new(tokio::sync::Semaphore::new(2)),
                catalog_reader: catalog_reader.clone(),
                skill_catalog_reader: skill_catalog_reader.clone(),
                codex: codex.clone(),
                claude: claude.clone(),
                claude_controls: crate::api::claude_control::Controls::from_environment(),
                zcode: zcode.clone(),
                antigravity: antigravity.clone(),
                antigravity_images: Default::default(),
                antigravity_controls: Default::default(),
                deepseek: deepseek.clone(),
                deepseek_controls: Default::default(),
                deepseek_images: Default::default(),
                receipts: receipts.clone(),
                project_registry: project_registry.clone(),
                cli_project_registry: cli_project_registry.clone(),
                profile_root: directory.root().to_path_buf(),
                uploads: uploads.clone(),
                creation_factory: Arc::new(LocalCreationFactory),
                creation_slots: Arc::new(tokio::sync::Semaphore::new(1)),
                live_sessions: live_sessions.clone(),
                codex_predictions: Default::default(),
                delete_locks: delete_locks.clone(),
                async_question_locks: async_question_locks.clone(),
                resume_lock: resume_lock.clone(),
                profile: profile.clone(),
                codex_enabled: codex_enabled.clone(),
                profile_write_lock: profile_write_lock.clone(),
                updates: updates.clone(),
                mobile_updates: mobile_updates.clone(),
                mobile_events: mobile_events.clone(),
                notification_lock: notification_lock.clone(),
                notification_wakeup: notification_wakeup.clone(),
                system_notifications: system_notifications.clone(),
                shutdown: shutdown.clone(),
                terminals: terminals.clone(),
                #[cfg(target_os = "linux")]
                harness: harness.clone(),
            })
        };
        let served_entries = listeners
            .iter()
            .map(|listener| {
                let address = listener.local_addr()?;
                Ok(entry(address, address.ip().is_loopback()))
            })
            .collect::<Result<Vec<_>>>()?;
        let urls = served_entries
            .iter()
            .map(|entry| entry.origin.clone())
            .collect();
        // Private worker operations must observe the exact controls admitted by
        // the HTTP Continue action. A second loopback entry loses that binding.
        let management = served_entries
            .iter()
            .find(|entry| entry.local_management)
            .cloned()
            .unwrap_or_else(|| entry(local_address, true));
        let mut entries = vec![management];
        entries.extend(
            served_entries
                .iter()
                .filter(|entry| !entry.local_management)
                .cloned(),
        );
        // The account-Web router has no public listener and never inherits loopback administration.
        let cloud_entry = entry(local_address, false);
        tokio::spawn(crate::notifications::delivery_worker(entries[0].clone()));
        tokio::spawn(crate::accounts::outlook::worker(entries[0].clone()));
        tokio::spawn(crate::notifications::completion_worker(entries[0].clone()));
        tokio::spawn(crate::notifications::deepseek_worker(entries[0].clone()));
        log(directory, "gateway ready")?;
        let mut http = JoinSet::new();
        for ((listener, entry), tls) in listeners
            .into_iter()
            .zip(&served_entries)
            .zip(lan.listeners)
        {
            if let Some(acceptor) = tls {
                http.spawn(crate::lan::serve(listener, acceptor, entry.clone()));
                continue;
            }
            http.spawn(
                axum::serve(
                    listener,
                    crate::api::router(entry.clone())
                        .into_make_service_with_connect_info::<SocketAddr>(),
                )
                .with_graceful_shutdown(shutdown.clone().cancelled_owned())
                .into_future(),
            );
        }
        let directory = directory.clone();
        let signal = shutdown.clone();
        let task = tokio::spawn(async move {
            let _lock = guard;
            let result = supervise(http, signal).await;
            log(
                &directory,
                if result.is_ok() {
                    "gateway stopped"
                } else {
                    "gateway listener error"
                },
            )?;
            result
        });
        tokio::spawn(crate::notifications::system::worker(entries[0].clone()));
        Ok(Self {
            entries,
            urls,
            cloud_entry,
            shutdown,
            task: Some(task),
        })
    }

    pub fn is_running(&self) -> bool {
        !self.shutdown.is_cancelled() && self.task.as_ref().is_some_and(|task| !task.is_finished())
    }

    pub fn instance(&self) -> Uuid {
        self.entries[0].instance
    }

    /// Called by the private Linux worker command, never exposed as an HTTP route.
    pub async fn antigravity_hook(&self, event: crate::HookEvent) -> Result<Value> {
        ensure!(self.is_running());
        crate::api::antigravity::hook(&self.entries[0], event).await
    }

    pub async fn antigravity_hook_result(&self, ticket: Uuid) -> Result<Value> {
        ensure!(self.is_running());
        crate::api::antigravity::hook_result(&self.entries[0], ticket).await
    }

    pub fn antigravity_enabled(&self) -> bool {
        self.is_running() && self.entries[0].antigravity.current().is_some()
    }

    pub async fn reset_antigravity_hooks(&self) {
        let service = &self.entries[0];
        service.antigravity_controls.reset_hooks().await;
    }

    pub fn status(&self) -> Value {
        if !self.is_running() {
            return json!({"running":false});
        }
        json!({"running":true,"pid":std::process::id(),"instanceId":self.instance(),
            "url":self.urls.first(),"urls":self.urls})
    }

    pub async fn client_inventory(&self) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        let service = self
            .entries
            .iter()
            .find(|entry| entry.local_management)
            .context("本机管理入口不可用")?;
        Ok(crate::api::client_inventory(service).await)
    }

    // Only the attached local console may request the registry for deployment.
    // The service never accepts an alias or starts an installer on its behalf.
    pub async fn managed_ssh_hosts(&self, digest: &str) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        let service = self
            .entries
            .iter()
            .find(|entry| entry.local_management)
            .context("本机管理入口不可用")?;
        ensure!(
            service
                .remote_library_factory
                .as_ref()
                .and_then(|factory| factory.helper_digest())
                == Some(digest),
            "网关与当前安装包的 SSH 助手不匹配"
        );
        ensure!(
            service
                .codex_enabled
                .load(std::sync::atomic::Ordering::Acquire),
            "本机 Codex 入口未启用"
        );
        let hosts = service
            .codex
            .remote_hosts()
            .await
            .map_err(|_| anyhow::anyhow!("无法读取受管 SSH 主机"))?;
        ensure!(hosts.len() <= 64, "受管 SSH 主机数量超过安全上限");
        Ok(Value::Array(
            hosts
                .into_iter()
                .map(|host| {
                    json!({
                        "hostId":host.host_id, "alias":host.alias, "displayName":host.display_name
                    })
                })
                .collect(),
        ))
    }

    pub async fn codex_identity(&self) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        let service = self
            .entries
            .iter()
            .find(|entry| entry.local_management)
            .context("本机管理入口不可用")?;
        ensure!(
            service
                .codex_enabled
                .load(std::sync::atomic::Ordering::Acquire),
            "本机 Codex 入口未启用"
        );
        let identity = service
            .codex
            .identity_snapshot()
            .await
            .map_err(|_| anyhow::anyhow!("无法读取本机 Codex 活动身份"))?;
        Ok(serde_json::to_value(identity)?)
    }

    pub async fn set_codex_enabled(&self, enabled: bool) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        let service = self
            .entries
            .iter()
            .find(|entry| entry.local_management)
            .context("本机管理入口不可用")?;
        service.set_codex_enabled(enabled).await?;
        Ok(crate::api::client_inventory(service).await)
    }

    pub fn register_pairing(&self, proof: crate::PairingProof) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.origin == proof.origin)
            .context("入口已失效")?;
        entry
            .auth
            .register_pairing(proof)
            .map_err(anyhow::Error::msg)
    }

    pub fn pairing(&self, command: Pairing) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        match command {
            Pairing::Create { ref url } => {
                let entry = self
                    .entries
                    .iter()
                    .find(|entry| entry.origin == url.trim_end_matches('/'))
                    .context("入口已失效")?;
                entry
                    .auth
                    .grant(command, &entry.origin)
                    .map_err(anyhow::Error::msg)
            }
            Pairing::Status { .. } | Pairing::Revoke { .. } => {
                // Every listener uses the same auth book. In particular, a
                // second revoke must not overwrite the first result.
                let entry = self.entries.first().context("入口已失效")?;
                entry
                    .auth
                    .grant(command, &entry.origin)
                    .map_err(anyhow::Error::msg)
            }
        }
    }

    pub fn auth_devices(&self, command: AuthDevicesCommand) -> Result<Value> {
        ensure!(self.is_running(), "网关已停止");
        let service = self
            .entries
            .iter()
            .find(|entry| entry.local_management)
            .context("本机管理入口不可用")?;
        service.auth.manage(command).map_err(anyhow::Error::msg)
    }

    #[cfg(target_os = "linux")]
    pub fn harness(&self, command: crate::HarnessCommand) -> Result<Value> {
        let service = self
            .entries
            .iter()
            .find(|entry| entry.local_management)
            .context("本机管理入口不可用")?;
        service.harness.control(service, command)
    }

    pub async fn stop(mut self) -> Result<()> {
        if let Some(entry) = self.entries.first() {
            #[cfg(target_os = "linux")]
            entry.harness.stop();
            entry.terminals.shutdown().await;
        }
        self.shutdown.cancel();
        self.cloud_entry.claude_controls.shutdown().await;
        for entry in &self.entries {
            entry.claude_controls.shutdown().await;
        }
        self.wait().await
    }

    pub async fn wait(&mut self) -> Result<()> {
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let result = task.await;
        self.task = None;
        result?
    }
}

impl Drop for RunningGateway {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

async fn supervise(
    mut http: JoinSet<std::io::Result<()>>,
    shutdown: CancellationToken,
) -> Result<()> {
    let _cancel = shutdown.clone().drop_guard();
    if http.is_empty() {
        shutdown.cancelled().await;
        return Ok(());
    }
    tokio::select! {
        biased;
        _ = shutdown.cancelled() => {},
        result = http.join_next() => {
            result.context("missing HTTP listener")???;
            ensure!(shutdown.is_cancelled(), "HTTP listener stopped unexpectedly");
        }
    }
    let drained = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(result) = http.join_next().await {
            result??;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    match drained {
        Ok(result) => result,
        Err(_) => {
            http.shutdown().await;
            Ok(())
        }
    }
}

fn log(directory: &Directory, message: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.root().join("gateway.log"))?;
    writeln!(
        file,
        "{} {message}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
    )?;
    Ok(())
}
