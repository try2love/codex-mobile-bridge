use crate::app_server::{AppServerClient, AppServerError};
use anyhow::{Context, Result, ensure};
use bridge_domain::RuntimeOwnerIdentity;
#[cfg(any(windows, target_os = "linux"))]
use bridge_domain::RuntimeSocketIdentity;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use bridge_domain::{CanonicalPath, DaemonProcessIdentity, PathFlavor};
use std::collections::BTreeMap;
#[cfg(windows)]
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod hosted;

#[derive(Clone, Debug, Eq, PartialEq)]
enum LocalEndpoint {
    Native,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    Hosted(Box<RuntimeOwnerIdentity>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalRuntime {
    home: PathBuf,
    executable: PathBuf,
    socket_path: PathBuf,
    endpoint: LocalEndpoint,
}

pub struct ConnectedRuntime {
    pub client: AppServerClient,
    pub owner: Option<RuntimeOwnerIdentity>,
}

impl LocalRuntime {
    /// Passive availability hint only. Connecting and writing require a verified owner.
    pub fn supports_live_session(home: &Path) -> bool {
        let socket = home.join("app-server-control/app-server-control.sock");
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::FileTypeExt;
            socket
                .metadata()
                .is_ok_and(|data| data.file_type().is_socket())
        }
        #[cfg(not(target_os = "linux"))]
        {
            cfg!(all(windows, target_arch = "x86_64")) && socket.exists()
        }
    }

    /// Availability hint only; the record cannot authorize a connection.
    pub fn supports_live_source(home: &Path, source: bridge_domain::Source) -> bool {
        match source {
            bridge_domain::Source::Desktop => {
                cfg!(any(windows, target_os = "linux", target_os = "macos"))
                    && home.join("bridge-rust-hosted/active.json").exists()
            }
            bridge_domain::Source::Cli | bridge_domain::Source::Ide => {
                Self::supports_live_session(home)
            }
        }
    }

    pub fn discover(home: impl AsRef<Path>) -> Result<Self> {
        let home = home
            .as_ref()
            .canonicalize()
            .context("Codex 数据目录不可用")?;
        ensure!(home.is_dir(), "Codex 数据目录不是文件夹");
        let executable = resolve_executable(&home).context("找不到可用的 Codex 原生运行时")?;
        Ok(Self {
            endpoint: LocalEndpoint::Native,
            socket_path: home.join("app-server-control/app-server-control.sock"),
            home,
            executable,
        })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn discover_for_source(
        home: impl AsRef<Path>,
        source: bridge_domain::Source,
    ) -> Result<Self> {
        if source == bridge_domain::Source::Desktop {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            {
                return hosted::discover(home.as_ref());
            }
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            {
                anyhow::bail!("此平台尚未开放 Hosted Desktop 接入");
            }
        }
        ensure!(
            matches!(
                source,
                bridge_domain::Source::Cli | bridge_domain::Source::Ide
            ),
            "此 Codex 来源不支持接入"
        );
        Self::discover(home)
    }
    pub fn is_hosted(&self) -> bool {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            matches!(self.endpoint, LocalEndpoint::Hosted(_))
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        {
            false
        }
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn daemon_socket_exists(&self) -> bool {
        self.endpoint == LocalEndpoint::Native && self.socket_path.exists()
    }

    pub async fn connect_existing(
        &self,
        connect_timeout: Duration,
    ) -> Result<ConnectedRuntime, AppServerError> {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let LocalEndpoint::Hosted(expected) = &self.endpoint {
            return hosted::connect(self, expected, connect_timeout).await;
        }
        self.connect_named(connect_timeout, "codex-mobile-bridge-rust")
            .await
    }

    /// Keep the same desktop index provenance as the short-lived App creator.
    pub async fn connect_app_creator(&self) -> Result<ConnectedRuntime, AppServerError> {
        if self.is_hosted() {
            return self.connect_existing(Duration::from_secs(5)).await;
        }
        self.connect_named(
            Duration::from_secs(5),
            crate::app_server_stdio::APP_SERVER_CLIENT_NAME,
        )
        .await
    }

    pub async fn connect_cli_creator(&self) -> Result<ConnectedRuntime, AppServerError> {
        self.connect_named(Duration::from_secs(5), "codex-mobile-bridge-cli")
            .await
    }

    async fn connect_named(
        &self,
        connect_timeout: Duration,
        client_name: &'static str,
    ) -> Result<ConnectedRuntime, AppServerError> {
        if self.endpoint != LocalEndpoint::Native {
            return Err(AppServerError::NotSent(
                "已选原 App 的 stdio writer，拒绝切换为独立服务".into(),
            ));
        }
        if !self.daemon_socket_exists() {
            return Err(AppServerError::InvalidArgument(
                "Codex 原生服务未提供现有控制套接字".into(),
            ));
        }
        #[cfg(windows)]
        let expected_generation = self.expected_daemon_generation()?;
        #[cfg(windows)]
        let before_owner = self
            .inspect_socket_owner(expected_generation.clone())
            .await?;
        #[cfg(target_os = "linux")]
        let before_owner = self.inspect_linux_socket_owner().await?;
        let client = AppServerClient::connect(
            &self.executable,
            &self.socket_path,
            &self.home,
            client_name,
            connect_timeout,
        )
        .await?;
        let actual = client
            .server_info()
            .get("codexHome")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                AppServerError::Unsupported("Codex 原生服务未返回数据目录，已拒绝连接".into())
            });
        let actual = match actual {
            Ok(path) => PathBuf::from(path),
            Err(error) => {
                client.close().await;
                return Err(error);
            }
        };
        let matches = actual.is_absolute()
            && actual
                .canonicalize()
                .is_ok_and(|actual| actual == self.home);
        if !matches {
            client.close().await;
            return Err(AppServerError::Unsupported(
                "Codex 原生服务属于其他数据目录，已拒绝连接".into(),
            ));
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            let diagnostics = client
                .request(
                    client.generation(),
                    "server/diagnostics",
                    serde_json::json!({}),
                    connect_timeout,
                    None,
                )
                .await;
            if !diagnostics.as_ref().is_ok_and(|reply| {
                crate::app_server::matches_server_process(reply, before_owner.pid)
            }) {
                client.close().await;
                return Err(AppServerError::Unsupported(
                    "无法确认 Codex 原生连接属于已核验的控制端点进程".into(),
                ));
            }
        }
        #[cfg(windows)]
        {
            let after = async {
                ensure_generation_unchanged(self, &expected_generation)?;
                let after_owner = self
                    .inspect_socket_owner(expected_generation.clone())
                    .await?;
                if after_owner != before_owner {
                    return Err(AppServerError::Unsupported(
                        "Codex 控制套接字的进程身份在连接期间发生变化".into(),
                    ));
                }
                runtime_owner_identity(self, &client, after_owner)
            }
            .await;
            match after {
                Ok(owner) => Ok(ConnectedRuntime {
                    client,
                    owner: Some(owner),
                }),
                Err(error) => {
                    client.close().await;
                    Err(error)
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            let after = async {
                let after_owner = self.inspect_linux_socket_owner().await?;
                if after_owner != before_owner {
                    return Err(AppServerError::Unsupported(
                        "Codex 控制套接字的进程身份在连接期间发生变化".into(),
                    ));
                }
                runtime_owner_identity_linux(self, client.server_info(), after_owner)
            }
            .await;
            match after {
                Ok(owner) => Ok(ConnectedRuntime {
                    client,
                    owner: Some(owner),
                }),
                Err(error) => {
                    client.close().await;
                    Err(error)
                }
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        Ok(ConnectedRuntime {
            client,
            owner: None,
        })
    }

    pub async fn verify_owner(
        &self,
        client: &AppServerClient,
        expected: &RuntimeOwnerIdentity,
    ) -> Result<(), AppServerError> {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let LocalEndpoint::Hosted(selected) = &self.endpoint {
            return hosted::verify(self, client, selected, expected);
        }
        if expected.socket.hosted().is_some() || client.hosted_identity().is_some() {
            return Err(AppServerError::NotSent(
                "Codex 来源与原生运行时连接不一致".into(),
            ));
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            if !client.is_connected() {
                return Err(AppServerError::NotSent(
                    "Codex app-server connection is closed".into(),
                ));
            }
            let generation = self.expected_daemon_generation()?;
            let socket_owner = self.inspect_socket_owner(generation).await?;
            let actual = runtime_owner_identity(self, client, socket_owner)?;
            if actual != *expected {
                return Err(AppServerError::Unsupported(
                    "Codex 原生运行时身份已变化".into(),
                ));
            }
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            if !client.is_connected() {
                return Err(AppServerError::NotSent(
                    "Codex app-server connection is closed".into(),
                ));
            }
            let socket_owner = self.inspect_linux_socket_owner().await?;
            let actual = runtime_owner_identity_linux(self, client.server_info(), socket_owner)?;
            if actual != *expected {
                return Err(AppServerError::Unsupported(
                    "Codex 原生运行时身份已变化".into(),
                ));
            }
            Ok(())
        }
        #[cfg(not(any(all(windows, target_arch = "x86_64"), target_os = "linux")))]
        {
            let _ = (client, expected);
            Err(AppServerError::Unsupported(
                "当前平台不支持 Codex 原生运行时身份核验".into(),
            ))
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub async fn read_verified_environment(
        &self,
        client: &AppServerClient,
        expected: &RuntimeOwnerIdentity,
        names: &[String],
    ) -> Result<BTreeMap<String, String>, AppServerError> {
        self.verify_owner(client, expected).await?;
        let owner = expected.daemon.clone();
        let names = names.to_vec();
        let values = tokio::task::spawn_blocking(move || {
            bridge_platform::read_verified_codex_environment(
                &bridge_platform::CodexSocketOwner {
                    pid: owner.pid,
                    creation_token: owner.creation_token,
                    image: owner.image.as_str().to_owned(),
                    user_identity: owner.user_identity,
                },
                &names,
            )
        })
        .await
        .map_err(|error| {
            AppServerError::Unsupported(format!("读取 Codex 守护进程环境失败: {error}"))
        })?
        .map_err(|error| {
            AppServerError::Unsupported(format!("读取 Codex 守护进程环境失败: {error}"))
        })?;
        self.verify_owner(client, expected).await?;
        Ok(values)
    }

    #[cfg(not(all(windows, target_arch = "x86_64")))]
    pub async fn read_verified_environment(
        &self,
        _client: &AppServerClient,
        _expected: &RuntimeOwnerIdentity,
        _names: &[String],
    ) -> Result<BTreeMap<String, String>, AppServerError> {
        Err(AppServerError::Unsupported(
            "Codex 守护进程环境读取目前仅支持 Windows x64".into(),
        ))
    }

    #[cfg(windows)]
    pub fn managed_daemon(&self) -> Result<bridge_platform::CodexSocketOwner> {
        ensure!(managed_executable(&self.home).as_ref() == Some(&self.executable));
        let generation = self.expected_daemon_generation()?;
        let owner = bridge_platform::inspect_codex_socket_owner(
            &self.socket_path,
            &self.executable,
            &generation,
        )?;
        ensure_generation_unchanged(self, &generation)?;
        Ok(owner)
    }

    #[cfg(windows)]
    fn expected_daemon_generation(
        &self,
    ) -> Result<bridge_platform::CodexDaemonGeneration, AppServerError> {
        let state = self.home.join("app-server-daemon");
        let metadata = fs::symlink_metadata(&state).map_err(|error| {
            AppServerError::Unsupported(format!("Codex daemon 状态目录不可用: {error}"))
        })?;
        let attributes = windows_file_attributes(&metadata);
        if !metadata.is_dir() || attributes & 0x0000_0400 != 0 {
            return Err(AppServerError::Unsupported(
                "Codex daemon 状态目录不是可信目录".into(),
            ));
        }
        let path = state.join("daemon.pid");
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            AppServerError::Unsupported(format!(
                "Codex daemon 新版身份记录 daemon.pid 不可用: {error}"
            ))
        })?;
        if !metadata.is_file() || windows_file_attributes(&metadata) & 0x0000_0400 != 0 {
            return Err(AppServerError::Unsupported(
                "Codex daemon 身份记录不是普通文件".into(),
            ));
        }
        if metadata.len() > 64 * 1024 {
            return Err(AppServerError::Unsupported(
                "Codex daemon 身份记录超出大小限制".into(),
            ));
        }
        let contents = fs::read(&path).map_err(|error| {
            AppServerError::Unsupported(format!("Codex daemon 身份记录不可读: {error}"))
        })?;
        let value: serde_json::Value = serde_json::from_slice(&contents)
            .map_err(|_| AppServerError::Unsupported("Codex daemon 身份记录格式无效".into()))?;
        parse_daemon_generation(&value)
    }

    #[cfg(windows)]
    async fn inspect_socket_owner(
        &self,
        expected: bridge_platform::CodexDaemonGeneration,
    ) -> Result<bridge_platform::CodexSocketOwner, AppServerError> {
        let socket_path = self.socket_path.clone();
        let executable = self.executable.clone();
        tokio::task::spawn_blocking(move || {
            bridge_platform::inspect_codex_socket_owner(&socket_path, &executable, &expected)
        })
        .await
        .map_err(|error| AppServerError::Unsupported(format!("Codex 运行时身份探测失败: {error}")))?
        .map_err(|error| {
            AppServerError::Unsupported(format!("Codex 运行时身份未通过核验: {error}"))
        })
    }

    #[cfg(target_os = "linux")]
    async fn inspect_linux_socket_owner(
        &self,
    ) -> Result<bridge_platform::CodexSocketOwner, AppServerError> {
        let socket_path = self.socket_path.clone();
        let executable = self.executable.clone();
        tokio::task::spawn_blocking(move || {
            bridge_platform::inspect_linux_codex_socket_owner(&socket_path, &executable)
        })
        .await
        .map_err(|error| AppServerError::Unsupported(format!("Codex 运行时身份探测失败: {error}")))?
        .map_err(|error| {
            AppServerError::Unsupported(format!("Codex 运行时身份未通过核验: {error}"))
        })
    }
}

#[cfg(windows)]
fn ensure_generation_unchanged(
    runtime: &LocalRuntime,
    expected: &bridge_platform::CodexDaemonGeneration,
) -> Result<(), AppServerError> {
    if runtime.expected_daemon_generation()? != *expected {
        return Err(AppServerError::Unsupported(
            "Codex daemon PID 记录在连接期间发生变化".into(),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn runtime_owner_identity(
    runtime: &LocalRuntime,
    client: &AppServerClient,
    socket_owner: bridge_platform::CodexSocketOwner,
) -> Result<RuntimeOwnerIdentity, AppServerError> {
    let codex_home = canonical_windows_path(&runtime.home)?;
    let selected_executable = CanonicalPath::new(socket_owner.image.clone(), PathFlavor::Windows)
        .map_err(|error| AppServerError::Unsupported(error.to_string()))?;
    let selected_version = crate::app_server::current_server_version(client.server_info())
        .ok_or_else(|| AppServerError::Unsupported("Codex 原生服务未提供可验证的版本身份".into()))?
        .to_owned();
    let socket_path = canonical_control_socket_path(&runtime.socket_path)?;
    let owner = RuntimeOwnerIdentity {
        codex_home,
        selected_executable: selected_executable.clone(),
        selected_version,
        daemon: DaemonProcessIdentity {
            pid: socket_owner.pid,
            creation_token: socket_owner.creation_token,
            image: selected_executable,
            user_identity: socket_owner.user_identity,
        },
        socket: RuntimeSocketIdentity {
            path: socket_path,
            peer_pid: socket_owner.pid,
        }
        .into(),
    };
    owner
        .validate()
        .map_err(|error| AppServerError::Unsupported(error.to_string()))?;
    Ok(owner)
}

#[cfg(windows)]
fn canonical_windows_path(path: &Path) -> Result<CanonicalPath, AppServerError> {
    let canonical = path
        .canonicalize()
        .map_err(|error| AppServerError::Unsupported(format!("Codex 路径无法规范化: {error}")))?;
    let value = canonical
        .to_str()
        .ok_or_else(|| AppServerError::Unsupported("Codex 路径无法转换为 Unicode".into()))?;
    CanonicalPath::new(value, PathFlavor::Windows)
        .map_err(|error| AppServerError::Unsupported(error.to_string()))
}

// The identity is the control entry in the selected home. Linux may link this
// entry to a private socket in /tmp, which the platform peer probe verifies.
#[cfg(any(windows, target_os = "linux"))]
fn canonical_control_socket_path(path: &Path) -> Result<CanonicalPath, AppServerError> {
    if !path.is_absolute() {
        return Err(AppServerError::Unsupported(
            "Codex control socket path is not absolute".into(),
        ));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| {
            AppServerError::Unsupported("Codex control socket parent is missing".into())
        })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && !name.contains('\\') && !name.contains('/'))
        .ok_or_else(|| {
            AppServerError::Unsupported("Codex control socket file name is invalid".into())
        })?;
    #[cfg(windows)]
    let canonical_parent = canonical_windows_path(parent)?;
    #[cfg(target_os = "linux")]
    let canonical_parent = canonical_posix_path(parent)?;
    let socket = PathBuf::from(canonical_parent.as_str()).join(file_name);
    let value = socket.to_str().ok_or_else(|| {
        AppServerError::Unsupported("Codex control socket path is not valid Unicode".into())
    })?;
    CanonicalPath::new(value, canonical_parent.flavor())
        .map_err(|error| AppServerError::Unsupported(error.to_string()))
}

#[cfg(target_os = "linux")]
fn runtime_owner_identity_linux(
    runtime: &LocalRuntime,
    server_info: &serde_json::Value,
    socket_owner: bridge_platform::CodexSocketOwner,
) -> Result<RuntimeOwnerIdentity, AppServerError> {
    let codex_home = canonical_posix_path(&runtime.home)?;
    let actual_home = server_info
        .get("codexHome")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            AppServerError::Unsupported("Codex 原生服务未返回数据目录，已拒绝连接".into())
        })?;
    let actual_home = PathBuf::from(actual_home).canonicalize().map_err(|error| {
        AppServerError::Unsupported(format!("Codex 数据目录无法规范化: {error}"))
    })?;
    if actual_home != runtime.home {
        return Err(AppServerError::Unsupported(
            "Codex 原生服务属于其他数据目录，已拒绝连接".into(),
        ));
    }
    let selected_executable = CanonicalPath::new(socket_owner.image, PathFlavor::Posix)
        .map_err(|error| AppServerError::Unsupported(error.to_string()))?;
    let selected_version = crate::app_server::current_server_version(server_info)
        .ok_or_else(|| AppServerError::Unsupported("Codex 原生服务未提供可验证的版本身份".into()))?
        .to_owned();
    let socket_path = canonical_control_socket_path(&runtime.socket_path)?;
    let owner = RuntimeOwnerIdentity {
        codex_home,
        selected_executable: selected_executable.clone(),
        selected_version,
        daemon: DaemonProcessIdentity {
            pid: socket_owner.pid,
            creation_token: socket_owner.creation_token,
            image: selected_executable,
            user_identity: socket_owner.user_identity,
        },
        socket: RuntimeSocketIdentity {
            path: socket_path,
            peer_pid: socket_owner.pid,
        }
        .into(),
    };
    owner
        .validate()
        .map_err(|error| AppServerError::Unsupported(error.to_string()))?;
    Ok(owner)
}

#[cfg(target_os = "linux")]
fn canonical_posix_path(path: &Path) -> Result<CanonicalPath, AppServerError> {
    let canonical = path
        .canonicalize()
        .map_err(|error| AppServerError::Unsupported(format!("Codex 路径无法规范化: {error}")))?;
    let value = canonical
        .to_str()
        .ok_or_else(|| AppServerError::Unsupported("Codex 路径无法转换为 UTF-8".into()))?;
    CanonicalPath::new(value, PathFlavor::Posix)
        .map_err(|error| AppServerError::Unsupported(error.to_string()))
}

#[cfg(windows)]
fn parse_daemon_generation(
    value: &serde_json::Value,
) -> Result<bridge_platform::CodexDaemonGeneration, AppServerError> {
    let pid = value
        .get("pid")
        .and_then(serde_json::Value::as_u64)
        .filter(|pid| *pid > 0 && *pid <= u32::MAX as u64)
        .ok_or_else(|| AppServerError::Unsupported("Codex daemon PID 记录无效".into()))?
        as u32;
    let creation_token = match value.get("processStartTime") {
        Some(serde_json::Value::String(token)) => token.clone(),
        Some(serde_json::Value::Number(token)) => token
            .as_u64()
            .map(|value| value.to_string())
            .ok_or_else(|| AppServerError::Unsupported("Codex daemon 创建时间记录无效".into()))?,
        _ => {
            return Err(AppServerError::Unsupported(
                "Codex daemon 创建时间记录缺失".into(),
            ));
        }
    };
    if creation_token.is_empty()
        || creation_token.len() > 20
        || !creation_token.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(AppServerError::Unsupported(
            "Codex daemon 创建时间记录无效".into(),
        ));
    }
    Ok(bridge_platform::CodexDaemonGeneration {
        pid,
        creation_token,
    })
}

#[cfg(windows)]
fn windows_file_attributes(metadata: &std::fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes()
}

fn resolve_executable(home: &Path) -> Option<PathBuf> {
    managed_executable(home)
        .or_else(path_executable)
        .or_else(user_local_executable)
        .or_else(bundled_executable)
}

fn managed_executable(home: &Path) -> Option<PathBuf> {
    let dedicated = home.join("packages/app-server-daemon");
    let state = home.join("app-server-daemon");
    let dedicated_markers = [
        dedicated.join("current"),
        state.join("daemon.pid"),
        state.join("daemon.stderr.log"),
        state.join("daemon-updater.pid"),
        state.join("daemon-updater.stderr.log"),
    ];
    if !dedicated_markers
        .iter()
        .any(|path| path_exists_including_symlink(path))
    {
        return None;
    }
    let name = executable_name();
    [
        dedicated.join("current/bin").join(name),
        dedicated.join("current").join(name),
    ]
    .into_iter()
    .find(|candidate| usable_executable(candidate))
}

fn path_exists_including_symlink(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

#[cfg(windows)]
fn executable_name() -> &'static str {
    "codex.exe"
}

#[cfg(not(windows))]
fn executable_name() -> &'static str {
    "codex"
}

fn bundled_executable() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut local_runtimes = local_app_data().into_iter().flat_map(|local| {
            [
                local.join("Programs/Codex/resources/codex.exe"),
                local.join("Programs/ChatGPT/resources/codex.exe"),
            ]
        });
        local_runtimes
            .find(|candidate| usable_executable(candidate))
            .or_else(bridge_platform::registered_codex_runtime)
            .or_else(|| {
                let root = local_app_data()?.join("OpenAI/Codex/bin");
                cached_runtime_candidates(&root)
                    .into_iter()
                    .find(|candidate| usable_executable(candidate))
            })
    }
    #[cfg(target_os = "macos")]
    {
        [
            PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex"),
            PathBuf::from("/Applications/Codex.app/Contents/Resources/codex-cli/bin/codex"),
        ]
        .into_iter()
        .find(|candidate| usable_executable(candidate))
    }
    #[cfg(target_os = "linux")]
    {
        let mut roots = Vec::new();
        for name in ["chatgpt", "codex"] {
            if let Some(launcher) = find_on_path(name) {
                let resolved = launcher.canonicalize().unwrap_or(launcher);
                if let Some(parent) = resolved.parent() {
                    roots.push(parent.to_path_buf());
                }
            }
        }
        roots.extend(
            [
                "/opt/ChatGPT",
                "/opt/chatgpt",
                "/opt/Codex",
                "/opt/codex",
                "/usr/lib/chatgpt",
                "/usr/lib/codex",
            ]
            .into_iter()
            .map(PathBuf::from),
        );
        linux_bundle_candidates(&roots)
            .into_iter()
            .find(|candidate| usable_executable(candidate))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

fn user_local_executable() -> Option<PathBuf> {
    let name = executable_name();
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .map(|home| home.join(".local/bin").join(name))
        .filter(|candidate| usable_executable(candidate))
}

fn path_executable() -> Option<PathBuf> {
    find_on_path(executable_name())
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| usable_executable(candidate))
}

#[cfg(any(target_os = "linux", test))]
fn linux_bundle_candidates(roots: &[PathBuf]) -> Vec<PathBuf> {
    roots
        .iter()
        .flat_map(|root| {
            [
                root.join("resources/codex-cli/bin/codex"),
                root.join("resources/codex"),
            ]
        })
        .collect()
}

#[cfg(windows)]
fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .map(|home| home.join("AppData/Local"))
        })
}

#[cfg(windows)]
fn cached_runtime_candidates(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut candidates = entries
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let candidate = entry.path().join("codex.exe");
            let metadata = candidate.metadata().ok()?;
            metadata.is_file().then(|| {
                (
                    metadata.modified().unwrap_or(std::time::UNIX_EPOCH),
                    candidate,
                )
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1)));
    candidates
        .into_iter()
        .map(|(_, candidate)| candidate)
        .collect()
}

fn usable_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_availability_never_substitutes_a_different_endpoint() {
        use bridge_domain::Source;
        // Linux sockaddr_un has a small path limit, independent of Cargo's
        // possibly long ext4 build-cache TMPDIR.
        #[cfg(target_os = "linux")]
        let root = tempfile::tempdir_in("/tmp").unwrap();
        #[cfg(not(target_os = "linux"))]
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        std::fs::create_dir(home.join("app-server-control")).unwrap();
        #[cfg(any(windows, target_os = "linux"))]
        let socket = home.join("app-server-control/app-server-control.sock");
        #[cfg(windows)]
        std::fs::write(&socket, b"availability hint only").unwrap();
        #[cfg(target_os = "linux")]
        let _socket = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert!(!LocalRuntime::supports_live_source(home, Source::Desktop));
        assert_eq!(
            LocalRuntime::supports_live_source(home, Source::Ide),
            LocalRuntime::supports_live_source(home, Source::Cli)
        );
        assert_eq!(
            LocalRuntime::supports_live_source(home, Source::Cli),
            cfg!(any(
                target_os = "linux",
                all(windows, target_arch = "x86_64")
            ))
        );
        std::fs::create_dir(home.join("bridge-rust-hosted")).unwrap();
        std::fs::write(home.join("bridge-rust-hosted/active.json"), b"{}").unwrap();
        assert_eq!(
            LocalRuntime::supports_live_source(home, Source::Desktop),
            cfg!(any(windows, target_os = "linux", target_os = "macos"))
        );
        assert!(LocalRuntime::discover_for_source(home, Source::Desktop).is_err());
    }
    use std::fs;

    fn executable_path(root: &Path) -> PathBuf {
        root.join("packages/app-server-daemon/current/bin")
            .join(executable_name())
    }

    fn create_executable(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"fixture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    #[test]
    fn prefers_the_selected_managed_daemon_package() {
        let root = tempfile::tempdir().unwrap();
        let managed = executable_path(root.path());
        create_executable(&managed);
        assert_eq!(managed_executable(root.path()), Some(managed));
    }

    #[test]
    fn ignores_legacy_standalone_package_and_state_markers() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("app-server-daemon");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("app-server.pid"), b"fixture").unwrap();
        let legacy = root
            .path()
            .join("packages/standalone/current/bin")
            .join(executable_name());
        create_executable(&legacy);
        assert_eq!(managed_executable(root.path()), None);
    }

    #[test]
    fn does_not_return_a_missing_managed_cli() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(managed_executable(root.path()), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_managed_current_symlink_still_selects_its_package() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let current = root.path().join("packages/app-server-daemon/current");
        fs::create_dir_all(current.parent().unwrap()).unwrap();
        symlink(root.path().join("missing-version"), &current).unwrap();
        let standalone = root
            .path()
            .join("packages/standalone/current/bin")
            .join(executable_name());
        create_executable(&standalone);

        assert!(path_exists_including_symlink(&current));
        assert_eq!(managed_executable(root.path()), None);
    }

    #[test]
    fn linux_bundle_search_uses_each_launcher_directory_before_system_roots() {
        let roots = vec![
            PathBuf::from("/fixture/chatgpt/bin"),
            PathBuf::from("/opt/Codex"),
        ];
        assert_eq!(
            linux_bundle_candidates(&roots),
            vec![
                PathBuf::from("/fixture/chatgpt/bin/resources/codex-cli/bin/codex"),
                PathBuf::from("/fixture/chatgpt/bin/resources/codex"),
                PathBuf::from("/opt/Codex/resources/codex-cli/bin/codex"),
                PathBuf::from("/opt/Codex/resources/codex"),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn cached_runtimes_are_limited_to_version_directories() {
        let root = tempfile::tempdir().unwrap();
        let latest = root.path().join("version-2/codex.exe");
        let older = root.path().join("version-1/codex.exe");
        let unexpected = root.path().join("codex.exe");
        create_executable(&latest);
        create_executable(&older);
        create_executable(&unexpected);

        let candidates = cached_runtime_candidates(root.path());
        assert_eq!(candidates.len(), 2);
        assert!(candidates.contains(&latest));
        assert!(candidates.contains(&older));
        assert!(!candidates.contains(&unexpected));
    }

    #[tokio::test]
    async fn refuses_legacy_socket_fallback_when_current_socket_is_missing() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("app-server-control.sock"),
            b"legacy socket marker",
        )
        .unwrap();
        let runtime = LocalRuntime {
            endpoint: LocalEndpoint::Native,
            home: root.path().to_path_buf(),
            executable: root.path().join(executable_name()),
            socket_path: root.path().join("missing.sock"),
        };
        assert!(!runtime.daemon_socket_exists());
        let result = runtime.connect_existing(Duration::from_millis(10)).await;
        assert!(matches!(result, Err(AppServerError::InvalidArgument(_))));
    }
}

#[cfg(all(test, windows))]
mod windows_generation_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_pid_and_filetime_from_the_native_record() {
        assert_eq!(
            parse_daemon_generation(&json!({"pid":4321,"processStartTime":"134111234567890123"}))
                .unwrap(),
            bridge_platform::CodexDaemonGeneration {
                pid: 4321,
                creation_token: "134111234567890123".into(),
            }
        );
        assert_eq!(
            parse_daemon_generation(&json!({"pid":4321,"processStartTime":134111234567890123_u64}))
                .unwrap()
                .creation_token,
            "134111234567890123"
        );
    }

    #[test]
    fn derives_socket_identity_from_its_canonical_parent_without_resolving_the_socket_leaf() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("app-server-control");
        fs::create_dir_all(&parent).unwrap();
        let socket = parent.join("app-server-control.sock");
        assert!(!socket.exists());

        let canonical = canonical_control_socket_path(&socket).unwrap();
        let expected = parent
            .canonicalize()
            .unwrap()
            .join("app-server-control.sock");

        assert_eq!(canonical.as_str(), expected.to_str().unwrap());
        assert_eq!(canonical.flavor(), PathFlavor::Windows);
    }

    #[test]
    fn socket_identity_requires_an_existing_canonical_parent() {
        let root = tempfile::tempdir().unwrap();
        let socket = root
            .path()
            .join("missing-parent")
            .join("app-server-control.sock");
        assert!(canonical_control_socket_path(&socket).is_err());
    }

    #[test]
    fn rejects_incomplete_or_malformed_native_process_generations() {
        for value in [
            json!({"pid":0,"processStartTime":"134111234567890123"}),
            json!({"pid":4321,"processStartTime":""}),
            json!({"pid":4321,"processStartTime":"not-a-filetime"}),
            json!({"pid":4321,"processStartTime":-1}),
            json!({"pid":"4321","processStartTime":"134111234567890123"}),
        ] {
            assert!(parse_daemon_generation(&value).is_err(), "{value}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_owner_identity_tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn verified_private_socket_outside_home_keeps_the_control_link_identity() {
        use std::os::unix::{fs::symlink, net::UnixListener};

        let home = tempfile::tempdir().unwrap();
        let control = home.path().join("app-server-control");
        fs::create_dir(&control).unwrap();
        let link = control.join("app-server-control.sock");
        let external = tempfile::tempdir_in("/tmp").unwrap();
        let socket = external.path().join("test.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&socket, &link).unwrap();
        let executable = std::env::current_exe().unwrap();
        let peer = bridge_platform::inspect_linux_codex_socket_owner(&link, &executable).unwrap();
        let runtime = LocalRuntime {
            endpoint: LocalEndpoint::Native,
            home: home.path().to_owned(),
            executable,
            socket_path: link.clone(),
        };
        let info = json!({"codexHome":home.path(),"userAgent":"Codex CLI/1.2.3"});
        let owner = runtime_owner_identity_linux(&runtime, &info, peer).unwrap();
        assert_eq!(
            owner.socket.native().unwrap().path.as_str(),
            link.to_str().unwrap()
        );
        assert_eq!(owner.socket.native().unwrap().peer_pid, std::process::id());
    }

    #[test]
    fn maps_verified_linux_owner_into_posix_runtime_identity() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("codex-home");
        let socket_parent = home.join("app-server-control");
        let socket = socket_parent.join("app-server-control.sock");
        let executable = root.path().join("codex");
        fs::create_dir_all(&socket_parent).unwrap();
        fs::write(&socket, b"synthetic socket path").unwrap();
        fs::write(&executable, b"synthetic executable").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let home = home.canonicalize().unwrap();
        let executable = executable.canonicalize().unwrap();
        let runtime = LocalRuntime {
            endpoint: LocalEndpoint::Native,
            home: home.clone(),
            executable: executable.clone(),
            socket_path: socket,
        };
        let server_info = json!({
            "codexHome": home.to_string_lossy(),
            "userAgent": "Codex CLI/1.2.3"
        });
        let selected_executable = executable.to_string_lossy().into_owned();
        let socket_owner = bridge_platform::CodexSocketOwner {
            pid: 4321,
            creation_token: "87654321".into(),
            image: selected_executable.clone(),
            user_identity: format!("uid:{}", unsafe { libc::geteuid() }),
        };

        let owner = runtime_owner_identity_linux(&runtime, &server_info, socket_owner).unwrap();

        assert_eq!(owner.codex_home.as_str(), home.to_string_lossy().as_ref());
        assert_eq!(owner.codex_home.flavor(), PathFlavor::Posix);
        assert_eq!(owner.selected_executable.as_str(), selected_executable);
        assert_eq!(owner.selected_executable.flavor(), PathFlavor::Posix);
        assert_eq!(owner.socket.native().unwrap().peer_pid, 4321);
        assert_eq!(owner.daemon.creation_token, "87654321");
        owner.validate().unwrap();
    }

    #[test]
    fn rejects_a_runtime_identity_for_another_codex_home() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("codex-home");
        let other_home = root.path().join("other-home");
        let socket_parent = home.join("app-server-control");
        fs::create_dir_all(&socket_parent).unwrap();
        fs::create_dir_all(&other_home).unwrap();
        let socket = socket_parent.join("app-server-control.sock");
        let executable = root.path().join("codex");
        fs::write(&socket, b"synthetic socket path").unwrap();
        fs::write(&executable, b"synthetic executable").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let home = home.canonicalize().unwrap();
        let runtime = LocalRuntime {
            endpoint: LocalEndpoint::Native,
            home,
            executable: executable.canonicalize().unwrap(),
            socket_path: socket,
        };
        let server_info = json!({
            "codexHome": other_home.canonicalize().unwrap().to_string_lossy(),
            "userAgent": "Codex CLI/1.2.3"
        });
        let socket_owner = bridge_platform::CodexSocketOwner {
            pid: 4321,
            creation_token: "87654321".into(),
            image: executable
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            user_identity: format!("uid:{}", unsafe { libc::geteuid() }),
        };

        assert!(runtime_owner_identity_linux(&runtime, &server_info, socket_owner).is_err());
    }
}
