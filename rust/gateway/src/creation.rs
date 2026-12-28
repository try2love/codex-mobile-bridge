use async_trait::async_trait;
pub(crate) use bridge_codex::creation::CreationSession;
use bridge_codex::{
    LocalRuntime,
    app_server_stdio::{StdioAppServer, StdioRequestError},
    catalog::creation::Choice,
    creation::{EmptyThread, OwnerSession},
};
use bridge_storage::{CreationReservation, Journal};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub(crate) struct SelectedRuntime {
    pub home: PathBuf,
    pub executable: PathBuf,
}

#[async_trait]
pub(crate) trait CreationFactory: Send + Sync {
    async fn select(&self, codex_home: PathBuf) -> Result<SelectedRuntime, String>;
    async fn supports_project_creation(&self, _runtime: &SelectedRuntime) -> Result<bool, String> {
        Ok(false)
    }
    fn supports_models(&self, home: &Path) -> bool {
        LocalRuntime::supports_live_session(home)
    }
    async fn connect_owner(
        &self,
        runtime: &SelectedRuntime,
        cli: bool,
    ) -> Result<Box<dyn CreationSession>, StdioRequestError>;
    fn open_thread(&self, thread_id: Uuid) -> bool;
    async fn launch(
        &self,
        runtime: &SelectedRuntime,
        cwd: &Path,
    ) -> Result<Box<dyn CreationSession>, StdioRequestError>;
}

pub(crate) struct LocalCreationFactory;

struct StdioCreationSession(StdioAppServer);

#[async_trait]
impl CreationSession for StdioCreationSession {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, StdioRequestError> {
        self.0.request(method, params).await
    }

    async fn close(self: Box<Self>) -> Result<(), StdioRequestError> {
        self.0.close().await
    }
}

#[async_trait]
impl CreationFactory for LocalCreationFactory {
    async fn connect_owner(
        &self,
        selected: &SelectedRuntime,
        cli: bool,
    ) -> Result<Box<dyn CreationSession>, StdioRequestError> {
        let home = selected.home.clone();
        let runtime = tokio::task::spawn_blocking(move || LocalRuntime::discover(home))
            .await
            .map_err(|e| StdioRequestError::NotSent(e.to_string()))?
            .map_err(|e| StdioRequestError::NotSent(e.to_string()))?;
        if runtime.home() != selected.home || runtime.executable() != selected.executable {
            return Err(StdioRequestError::NotSent("Codex 运行时已变化".into()));
        }
        let connection = if cli {
            runtime.connect_cli_creator().await
        } else {
            runtime.connect_app_creator().await
        }
        .map_err(|e| StdioRequestError::NotSent(e.to_string()))?;
        Ok(Box::new(OwnerSession {
            runtime,
            connection,
        }))
    }

    async fn select(&self, codex_home: PathBuf) -> Result<SelectedRuntime, String> {
        let runtime = tokio::task::spawn_blocking(move || LocalRuntime::discover(codex_home))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        Ok(SelectedRuntime {
            home: runtime.home().to_path_buf(),
            executable: runtime.executable().to_path_buf(),
        })
    }

    async fn launch(
        &self,
        runtime: &SelectedRuntime,
        cwd: &Path,
    ) -> Result<Box<dyn CreationSession>, StdioRequestError> {
        let server = StdioAppServer::launch(
            &runtime.executable,
            &runtime.home,
            cwd,
            Duration::from_secs(25),
        )
        .await?;
        Ok(Box::new(StdioCreationSession(server)))
    }

    async fn supports_project_creation(&self, runtime: &SelectedRuntime) -> Result<bool, String> {
        crate::projects::project_schema_supported(runtime.executable.clone()).await
    }

    fn open_thread(&self, thread_id: Uuid) -> bool {
        bridge_platform::open_codex_thread(thread_id).is_ok()
    }
}

#[derive(Debug)]
pub(crate) enum CreateFailure {
    InvalidModel,
    NotSent(String),
    Unknown(String),
    Conflict(String),
    Unavailable(String),
}

pub(crate) enum CreationProject {
    Independent,
    App(crate::projects::NativeProject),
    Cli(bridge_storage::ProjectEntry),
}

impl CreationProject {
    pub fn scope(&self) -> String {
        match self {
            Self::Independent => "local|independent".into(),
            Self::App(project) => project.key.clone(),
            Self::Cli(entry) => format!("cli|{}", entry.key),
        }
    }

    pub fn directory(&self) -> Option<&Path> {
        match self {
            Self::Independent => None,
            Self::App(project) => Some(&project.cwd),
            Self::Cli(entry) => Some(Path::new(&entry.cwd)),
        }
    }
}

pub(crate) struct CreateIntent<'a> {
    pub id: Uuid,
    pub title: &'a str,
    pub choice: &'a Choice,
}

pub(crate) async fn create_chat(
    journal: &Journal,
    profile_root: &Path,
    factory: &dyn CreationFactory,
    slots: &Arc<tokio::sync::Semaphore>,
    codex_home: PathBuf,
    request: CreateIntent<'_>,
    project: CreationProject,
) -> Result<Uuid, CreateFailure> {
    let CreateIntent {
        id: request_id,
        title,
        choice,
    } = request;
    let scope = project.scope();
    let cli = matches!(project, CreationProject::Cli(_));
    let (cwd, project_id, directory_identity) = match project {
        CreationProject::App(project) => (
            project.cwd,
            Some(project.id),
            Some(project.identity.object_id),
        ),
        CreationProject::Cli(entry) => (PathBuf::from(entry.cwd), None, Some(entry.object_id)),
        CreationProject::Independent => (
            independent_cwd(profile_root, request_id).map_err(CreateFailure::Unavailable)?,
            None,
            None,
        ),
    };
    if let Some(expected_identity) = directory_identity.as_deref() {
        ensure_project_identity(&cwd, expected_identity).map_err(CreateFailure::Conflict)?;
    }
    let runtime = factory
        .select(codex_home)
        .await
        .map_err(CreateFailure::Unavailable)?;
    let intent_fingerprint = intent_fingerprint(
        request_id,
        title,
        &cwd,
        project_id.as_deref(),
        directory_identity.as_deref(),
    );
    let intent_fingerprint = if cli {
        let mut hash = Sha256::new();
        hash.update(b"codex-cli-create-v1\0");
        hash.update(scope.as_bytes());
        hash.update(intent_fingerprint);
        hash.finalize().into()
    } else {
        intent_fingerprint
    };
    let intent_fingerprint = choice.bind_intent(intent_fingerprint);
    let runtime_fingerprint = runtime_fingerprint(&runtime).map_err(CreateFailure::Unavailable)?;
    let reservation = journal
        .reserve_creation(request_id, intent_fingerprint, runtime_fingerprint)
        .map_err(|error| CreateFailure::Conflict(error.to_string()))?;

    let (thread_id, create_and_materialize) = match reservation {
        CreationReservation::Unknown => {
            return Err(CreateFailure::Unknown(
                "上次创建结果尚未确认；请先检查 Codex 会话，不会自动重复创建".into(),
            ));
        }
        CreationReservation::Created {
            thread_id,
            complete: true,
        } => return Ok(thread_id),
        CreationReservation::Created {
            thread_id,
            complete: false,
        } => (Some(thread_id), false),
        CreationReservation::Reserved => (None, true),
    };

    let _slot = match slots.clone().try_acquire_owned() {
        Ok(slot) => slot,
        Err(_) => {
            if create_and_materialize
                && journal
                    .release_pending(
                        request_id,
                        intent_fingerprint,
                        runtime_fingerprint,
                        &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(
                            "creation capacity is busy"
                        )),
                    )
                    .is_err()
            {
                return Err(CreateFailure::Unknown(
                    "创建尚未发送，但忙碌回执不能安全释放".into(),
                ));
            }
            return Err(if create_and_materialize {
                CreateFailure::NotSent("Codex 正在创建其他聊天，请稍后再试".into())
            } else {
                CreateFailure::Unknown(
                    "上次创建尚待只读核验；Codex 正在处理其他聊天，请稍后检查".into(),
                )
            });
        }
    };

    if project_id.is_some() && create_and_materialize {
        let unsupported = match factory.supports_project_creation(&runtime).await {
            Ok(true) => None,
            Ok(false) => Some("此 Codex 版本尚未通过原生项目关联能力检查".into()),
            Err(message) => Some(format!("无法检查 Codex 原生项目关联能力：{message}")),
        };
        if let Some(detail) = unsupported {
            if journal
                .release_pending(
                    request_id,
                    intent_fingerprint,
                    runtime_fingerprint,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(detail.clone())),
                )
                .is_err()
            {
                return Err(CreateFailure::Unknown(
                    "项目能力检查未通过，但创建回执不能安全释放".into(),
                ));
            }
            return Err(CreateFailure::Unavailable(detail));
        }
    }

    if let Some(expected_identity) = directory_identity.as_deref()
        && let Err(message) = ensure_project_identity(&cwd, expected_identity)
    {
        if create_and_materialize
            && journal
                .release_pending(
                    request_id,
                    intent_fingerprint,
                    runtime_fingerprint,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(message.clone())),
                )
                .is_err()
        {
            return Err(CreateFailure::Unknown(
                "项目目录改变且创建回执不能安全释放；不会自动创建".into(),
            ));
        }
        return Err(CreateFailure::Conflict(message));
    }

    let connection = if cli || choice.selection().is_some() {
        factory.connect_owner(&runtime, cli).await
    } else {
        factory.launch(&runtime, &cwd).await
    };
    let mut app = match connection {
        Ok(app) => app,
        Err(StdioRequestError::NotSent(message)) => {
            if create_and_materialize {
                if journal
                    .release_pending(
                        request_id,
                        intent_fingerprint,
                        runtime_fingerprint,
                        &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(message.clone())),
                    )
                    .is_err()
                {
                    return Err(CreateFailure::Unknown(
                        "创建请求尚未发送，但回执不能安全释放；请检查后续状态，不会自动重试".into(),
                    ));
                }
            } else {
                return Err(CreateFailure::Unknown(
                    "线程已创建，但只读核验连接未能启动；不会重放创建或元数据写".into(),
                ));
            }
            return Err(CreateFailure::NotSent(message));
        }
        Err(StdioRequestError::Unknown(message)) if create_and_materialize => {
            if journal
                .release_pending(
                    request_id,
                    intent_fingerprint,
                    runtime_fingerprint,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(message.clone())),
                )
                .is_err()
            {
                return Err(CreateFailure::Unknown(
                    "创建请求尚未发送，但回执不能安全释放；请检查后续状态，不会自动重试".into(),
                ));
            }
            return Err(CreateFailure::NotSent(message));
        }
        Err(StdioRequestError::Unknown(message)) => {
            return Err(CreateFailure::Unknown(message));
        }
    };

    if let Some(expected_identity) = directory_identity.as_deref()
        && let Err(message) = ensure_project_identity(&cwd, expected_identity)
    {
        let _ = app.close().await;
        if create_and_materialize
            && journal
                .release_pending(
                    request_id,
                    intent_fingerprint,
                    runtime_fingerprint,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(message.clone())),
                )
                .is_err()
        {
            return Err(CreateFailure::Unknown(
                "项目目录改变且创建请求尚未发送，但回执不能安全释放；不会自动创建".into(),
            ));
        }
        return Err(if create_and_materialize {
            CreateFailure::Conflict(message)
        } else {
            CreateFailure::Unknown(format!(
                "线程已创建，但 Codex 连接启动期间项目目录身份改变；已跳过后续请求：{message}"
            ))
        });
    }

    let mut started_provider = None;
    let thread_id = match thread_id {
        Some(thread_id) => thread_id,
        None => {
            let mut params = json!({"cwd":cwd,"ephemeral":false});
            if let Some(project_id) = &project_id {
                params["projectId"] = json!(project_id);
            }
            if cli {
                params["threadSource"] = json!("cli");
            }
            let mut selected = None;
            if let Some(selection) = choice.selection() {
                let preflight = async {
                    let current = app.catalog(&scope, Some(&cwd)).await?;
                    current.apply(selection, &mut params)?;
                    if let Some(identity) = directory_identity.as_deref() {
                        ensure_project_identity(&cwd, identity).map_err(anyhow::Error::msg)?;
                    }
                    Ok::<_, anyhow::Error>(current.provider)
                }
                .await;
                match preflight {
                    Ok(provider) => selected = Some((selection, provider)),
                    Err(_) => {
                        let _ = app.close().await;
                        journal
                            .release_pending(
                                request_id,
                                intent_fingerprint,
                                runtime_fingerprint,
                                &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(
                                    "creation model preflight failed"
                                )),
                            )
                            .map_err(|e| CreateFailure::Unknown(e.to_string()))?;
                        return Err(CreateFailure::InvalidModel);
                    }
                }
            }
            let result = app.request("thread/start", params).await;
            let result = match result {
                Ok(result) => result,
                Err(StdioRequestError::NotSent(message)) => {
                    let _ = app.close().await;
                    if journal
                        .release_pending(
                            request_id,
                            intent_fingerprint,
                            runtime_fingerprint,
                            &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(message.clone())),
                        )
                        .is_err()
                    {
                        return Err(CreateFailure::Unknown(
                            "创建请求未送达，但其回执不能安全释放；不会自动重试".into(),
                        ));
                    }
                    return Err(CreateFailure::NotSent(message));
                }
                Err(StdioRequestError::Unknown(message)) => {
                    let _ = app.close().await;
                    return Err(CreateFailure::Unknown(message));
                }
            };
            // An unconfirmed selection must stay pending. A subsequent thread/read
            // can prove empty history, but cannot recover the original model receipt.
            if let Some((selection, provider)) = selected
                && let Err(error) = bridge_codex::catalog::creation::verify_start(
                    selection, &result, &provider, &cwd,
                )
            {
                let _ = app.close().await;
                return Err(CreateFailure::Unknown(error.to_string()));
            }
            if cli || choice.selection().is_some() {
                match bridge_codex::creation::confirmed_provider(&result, &cwd) {
                    Ok(provider) => started_provider = Some(provider.to_owned()),
                    Err(error) => {
                        let _ = app.close().await;
                        return Err(CreateFailure::Unknown(error.to_string()));
                    }
                }
            }
            let Some(thread_id) = result
                .get("thread")
                .and_then(|thread| thread.get("id"))
                .and_then(Value::as_str)
                .and_then(|value| Uuid::parse_str(value).ok())
                .filter(|thread_id| !thread_id.is_nil())
            else {
                let _ = app.close().await;
                return Err(CreateFailure::Unknown(
                    "Codex 已接收创建请求，但线程标识尚未确认；不会自动重试".into(),
                ));
            };
            if journal
                .record_created(
                    request_id,
                    intent_fingerprint,
                    runtime_fingerprint,
                    thread_id,
                )
                .is_err()
            {
                let _ = app.close().await;
                return Err(CreateFailure::Unknown(
                    "Codex 已创建线程，但创建回执无法保存；不会自动重试".into(),
                ));
            }
            if project_id
                .as_deref()
                .is_some_and(|expected| result["thread"]["projectId"].as_str() != Some(expected))
            {
                let _ = app.close().await;
                return Err(CreateFailure::Unknown(
                    "聊天已创建，但 Codex 未确认原生项目归属；不会重复创建".into(),
                ));
            }
            if let Some(expected_identity) = directory_identity.as_deref()
                && let Err(message) = ensure_project_identity(&cwd, expected_identity)
            {
                let _ = app.close().await;
                return Err(CreateFailure::Unknown(format!(
                    "聊天已创建，但项目目录身份改变；不会继续写入或重复创建：{message}"
                )));
            }
            thread_id
        }
    };

    let thread = EmptyThread {
        id: thread_id,
        cwd: &cwd,
        title,
        project: project_id.as_deref(),
        directory_identity: directory_identity.as_deref(),
    };
    let verified = thread.finish(app.as_mut(), create_and_materialize).await;
    let close = app.close().await;
    let provider = verified.map_err(|error| CreateFailure::Unknown(error.to_string()))?;
    if close.is_err() {
        return Err(CreateFailure::Unknown(
            "聊天已创建，但 Codex 连接未能正常关闭".into(),
        ));
    }
    if started_provider.is_some_and(|expected| expected != provider) {
        return Err(CreateFailure::Unknown("Codex 创建前后接入不一致".into()));
    }
    if cli || choice.selection().is_some() {
        let source = if cli {
            bridge_domain::Source::Cli
        } else {
            bridge_domain::Source::Desktop
        };
        thread
            .verify_index(&runtime.home, source, &provider)
            .await
            .map_err(|error| CreateFailure::Unknown(error.to_string()))?;
    }
    journal
        .mark_complete(
            request_id,
            intent_fingerprint,
            runtime_fingerprint,
            thread_id,
        )
        .map_err(|error| {
            CreateFailure::Unknown(format!(
                "聊天已创建，但完成回执无法保存；请先刷新列表确认：{error}"
            ))
        })?;
    Ok(thread_id)
}

fn independent_cwd(profile_root: &Path, request_id: Uuid) -> Result<PathBuf, String> {
    let profile_root = profile_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let root = profile_root.join("independent-chats");
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.to_string()),
    }
    let root_metadata = fs::symlink_metadata(&root).map_err(|error| error.to_string())?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err("独立会话目录不是受信任的文件夹".into());
    }
    let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
    if canonical_root.parent() != Some(profile_root.as_path()) {
        return Err("独立会话目录越过网关资料目录".into());
    }
    let target = canonical_root.join(request_id.to_string());
    match fs::create_dir(&target) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.to_string()),
    }
    let metadata = fs::symlink_metadata(&target).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("独立会话工作目录不是受信任的文件夹".into());
    }
    let canonical_target = target.canonicalize().map_err(|error| error.to_string())?;
    if canonical_target.parent() != Some(canonical_root.as_path()) {
        return Err("独立会话工作目录越过网关资料目录".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&canonical_root, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        fs::set_permissions(&canonical_target, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    Ok(canonical_target)
}

fn intent_fingerprint(
    request_id: Uuid,
    title: &str,
    cwd: &Path,
    project_id: Option<&str>,
    directory_identity: Option<&str>,
) -> [u8; 32] {
    if project_id.is_none() && directory_identity.is_none() {
        let mut hasher = Sha256::new();
        hasher.update(b"codex-app-independent-thread-v1\0");
        hasher.update(request_id.as_bytes());
        hasher.update(b"\0local|independent\0");
        hasher.update(title.as_bytes());
        hasher.update(b"\0");
        hasher.update(cwd.to_string_lossy().as_bytes());
        return hasher.finalize().into();
    }
    let mut hasher = Sha256::new();
    hasher.update(b"codex-app-empty-thread-v2\0");
    hasher.update(request_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(project_id.unwrap_or("local|independent").as_bytes());
    hasher.update(b"\0");
    hasher.update(directory_identity.unwrap_or_default().as_bytes());
    hasher.update(b"\0");
    hasher.update(title.as_bytes());
    hasher.update(b"\0");
    hasher.update(cwd.to_string_lossy().as_bytes());
    hasher.finalize().into()
}

fn runtime_fingerprint(runtime: &SelectedRuntime) -> Result<[u8; 32], String> {
    let executable = runtime
        .executable
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let metadata = executable.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("Codex 运行时路径不是文件".into());
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|time| (time.as_secs(), time.subsec_nanos()));
    let mut hasher = Sha256::new();
    hasher.update(b"codex-local-runtime-v1\0");
    hasher.update(runtime.home.to_string_lossy().as_bytes());
    hasher.update(b"\0");
    hasher.update(executable.to_string_lossy().as_bytes());
    hasher.update(metadata.len().to_le_bytes());
    if let Some((seconds, nanos)) = modified {
        hasher.update(seconds.to_le_bytes());
        hasher.update(nanos.to_le_bytes());
    }
    Ok(hasher.finalize().into())
}

fn ensure_project_identity(cwd: &Path, expected_identity: &str) -> Result<(), String> {
    let identity = bridge_platform::inspect_local_directory(cwd)
        .map_err(|error| format!("项目目录不可用或已变化：{error}"))?;
    if identity.object_id != expected_identity {
        return Err("项目目录对象已变化，请刷新项目列表后重试".into());
    }
    Ok(())
}
