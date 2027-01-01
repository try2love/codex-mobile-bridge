//! Unix original-App provider. Only its existing stdio writer is shared.
use super::{
    HostedIdentity, StdioHost,
    arguments::{app_server_arguments, auxiliary_arguments, stdio_arguments},
    client::HostedClient,
    control::{PROTOCOL, serve_admitted},
};
use crate::app_server::{AppServerClient, current_server_version, matches_server_process};
use anyhow::{Context, Result, ensure};
use bridge_platform::{
    LocalDirectoryIdentity,
    codex_hosted_unix::{
        UnixProcess,
        files::{HostedFiles, HostedRecord, pin_hosted_image},
        inspect_peer, verify_peer,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::{File, Metadata},
    io,
    os::{
        fd::AsFd,
        unix::{
            ffi::OsStrExt,
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            process::ExitStatusExt,
        },
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream},
    process::{Child, Command},
    task::JoinSet,
};
const INVALID: &str = "Unix 原 App、进程、私有目录或连接代次已变化";
pub const COMPONENT_PROTOCOL: &str = PROTOCOL;
mod component;
pub use component::HostedComponent;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Image {
    path: PathBuf,
    object: String,
}
fn object(m: &Metadata) -> String {
    format!(
        "unix:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec()
    )
}
impl Image {
    fn open(path: &Path) -> Result<(Self, File)> {
        let path = path.canonicalize()?;
        let file = pin_hosted_image(&path)?;
        Ok((
            Self {
                object: object(&file.metadata()?),
                path,
            },
            file,
        ))
    }
    fn pin(&self) -> Result<File> {
        let (actual, file) = Self::open(&self.path)?;
        ensure!(&actual == self, INVALID);
        Ok(file)
    }
    fn matches(&self, process: &UnixProcess) -> bool {
        self.path == process.image_path && self.object == process.image_object
    }
}
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    protocol: String,
    home: LocalDirectoryIdentity,
    application: Image,
    native: Image,
    adapter: Image,
    consumer: Image,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Permission {
    protocol: String,
    home: LocalDirectoryIdentity,
    adapter: Image,
    enabled: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProcessChain {
    pub app: UnixProcess,
    pub host: Option<UnixProcess>,
    pub adapter: UnixProcess,
    pub native: UnixProcess,
}
impl ProcessChain {
    fn verify(&self, settings: &Settings) -> Result<()> {
        if let Some(host) = &self.host {
            host.verify_child_of(&self.app)?;
            bridge_platform::codex_hosted_unix::application::verify_utility(
                &settings.application.path,
                host,
            )?;
        }
        self.adapter
            .verify_child_of(self.host.as_ref().unwrap_or(&self.app))?;
        self.native.verify_child_of(&self.adapter)?;
        ensure!(
            settings.application.matches(&self.app)
                && settings.adapter.matches(&self.adapter)
                && settings.native.matches(&self.native),
            INVALID
        );
        for image in [
            &settings.application,
            &settings.native,
            &settings.adapter,
            &settings.consumer,
        ] {
            image.pin()?;
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Active {
    protocol: String,
    settings: Settings,
    identity: HostedIdentity,
    processes: ProcessChain,
    endpoint: PathBuf,
    token: String,
}
pub struct HostedEndpoint {
    files: Arc<HostedFiles>,
    record: Active,
    settings: Vec<u8>,
    bytes: Vec<u8>,
}
fn enabled(files: &HostedFiles, settings: &Settings) -> Result<bool> {
    let Some(bytes) = files.read(HostedRecord::Launch)? else {
        return Ok(false);
    };
    let permission: Permission = serde_json::from_slice(&bytes)?;
    ensure!(
        permission.protocol == PROTOCOL
            && permission.home == settings.home
            && permission.adapter == settings.adapter,
        INVALID
    );
    Ok(permission.enabled)
}
fn socket_metadata(files: &HostedFiles, path: &Path) -> Result<Metadata> {
    let root = files
        .record_path(HostedRecord::Active)
        .parent()
        .context(INVALID)?
        .to_path_buf();
    ensure!(
        path.parent() == Some(root.as_path()) && path.as_os_str().as_bytes().len() < 100,
        INVALID
    );
    let name = path.file_name().and_then(|n| n.to_str()).context(INVALID)?;
    let id = name
        .strip_prefix("control-")
        .and_then(|n| n.strip_suffix(".sock"))
        .and_then(|n| uuid::Uuid::parse_str(n).ok())
        .filter(|id| !id.is_nil())
        .context(INVALID)?;
    ensure!(name == format!("control-{id}.sock"), INVALID);
    files.verify()?;
    let m = std::fs::symlink_metadata(path)?;
    ensure!(
        m.file_type().is_socket()
            && m.uid() == bridge_platform::secure_fs::effective_uid()
            && m.mode() & 0o7777 == 0o600
            && m.nlink() == 1,
        INVALID
    );
    Ok(m)
}
impl HostedEndpoint {
    pub fn discover(home: &Path) -> Result<Option<Self>> {
        let Some(files) = HostedFiles::open(home, false)? else {
            return Ok(None);
        };
        let Some(bytes) = files.read(HostedRecord::Active)? else {
            return Ok(None);
        };
        let settings = files.read(HostedRecord::Settings)?.context(INVALID)?;
        let record: Active = serde_json::from_slice(&bytes)?;
        if !enabled(&files, &record.settings)? {
            return Ok(None);
        }
        let value = Self {
            files: Arc::new(files),
            record,
            settings,
            bytes,
        };
        value.verify()?;
        Ok(Some(value))
    }
    pub fn identity(&self) -> &HostedIdentity {
        &self.record.identity
    }
    pub fn processes(&self) -> &ProcessChain {
        &self.record.processes
    }
    pub fn home_identity(&self) -> &LocalDirectoryIdentity {
        self.files.home_identity()
    }
    pub fn record_path(&self) -> PathBuf {
        self.files.record_path(HostedRecord::Active)
    }
    pub(crate) fn pipe_name(&self) -> Result<&str> {
        self.record.endpoint.to_str().context(INVALID)
    }
    pub fn verify(&self) -> Result<()> {
        self.files.verify()?;
        let record = &self.record;
        let settings: Settings = serde_json::from_slice(&self.settings)?;
        ensure!(
            record.protocol == PROTOCOL
                && settings.protocol == PROTOCOL
                && settings == record.settings
                && &settings.home == self.files.home_identity()
                && enabled(&self.files, &settings)?
                && self.files.read(HostedRecord::Settings)?.as_deref() == Some(&self.settings)
                && self.files.read(HostedRecord::Active)?.as_deref() == Some(&self.bytes),
            INVALID
        );
        ensure!(
            !record.identity.generation.is_nil()
                && record.identity.native_pid == record.processes.native.pid
                && record.token.len() == 64
                && record.token.bytes().all(|b| b.is_ascii_hexdigit())
                && current_server_version(&record.identity.server_info)
                    == Some(record.identity.version.as_str())
                && bridge_platform::verified_path::directory_identity(&record.identity.home)?
                    == settings.home,
            INVALID
        );
        let reported = record.identity.server_info["codexHome"]
            .as_str()
            .context(INVALID)?;
        ensure!(
            bridge_platform::verified_path::directory_identity(Path::new(reported))?
                == settings.home,
            INVALID
        );
        record.processes.verify(&settings)?;
        socket_metadata(&self.files, &record.endpoint)?;
        Ok(())
    }
    pub async fn connect(&self, timeout: Duration) -> Result<AppServerClient> {
        self.verify()?;
        let before = socket_metadata(&self.files, &self.record.endpoint)?;
        let stream =
            tokio::time::timeout(timeout, UnixStream::connect(&self.record.endpoint)).await??;
        verify_peer(stream.as_fd(), &self.record.processes.adapter)?;
        let after = socket_metadata(&self.files, &self.record.endpoint)?;
        ensure!(
            before.dev() == after.dev() && before.ino() == after.ino(),
            INVALID
        );
        self.verify()?;
        let client = AppServerClient::from_hosted(
            HostedClient::connect_admitted(
                stream,
                self.record.identity.clone(),
                &self.record.token,
                timeout,
            )
            .await?,
        );
        let verified = async {
            self.verify()?;
            let proof = client
                .request(
                    client.generation(),
                    "server/diagnostics",
                    serde_json::json!({}),
                    timeout,
                    None,
                )
                .await?;
            ensure!(
                matches_server_process(&proof, self.record.processes.native.pid),
                INVALID
            );
            self.verify()
        }
        .await;
        if let Err(error) = verified {
            client.close().await;
            return Err(error);
        }
        Ok(client)
    }
}
fn require_stopped(bytes: Option<&[u8]>) -> Result<()> {
    if let Some(bytes) = bytes {
        let active: Active = serde_json::from_slice(bytes)?;
        ensure!(active.protocol == PROTOCOL, INVALID);
        for expected in [
            &active.processes.app,
            &active.processes.adapter,
            &active.processes.native,
        ]
        .into_iter()
        .chain(active.processes.host.iter())
        {
            match UnixProcess::inspect(expected.pid) {
                Ok(actual) => ensure!(actual != *expected, "原 App 的 Hosted writer 仍在运行"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}
pub fn prepare(
    home: &Path,
    application: &Path,
    native: &Path,
    source: &Path,
    consumer: &Path,
) -> Result<PathBuf> {
    let files = HostedFiles::open(home, true)?.context(INVALID)?;
    let _lock = files.lock()?;
    let active = files.read(HostedRecord::Active)?;
    require_stopped(active.as_deref())?;
    let adapter = files.install_adapter(source)?;
    let settings = Settings {
        protocol: PROTOCOL.into(),
        home: files.home_identity().clone(),
        application: Image::open(application)?.0,
        native: Image::open(native)?.0,
        adapter: Image::open(&adapter)?.0,
        consumer: Image::open(consumer)?.0,
    };
    let previous = files.read(HostedRecord::Settings)?;
    files.replace(
        HostedRecord::Settings,
        previous.as_deref(),
        &serde_json::to_vec(&settings)?,
    )?;
    if let Some(active) = active {
        files.remove_active(&active)?;
    }
    set_permission(&files, &settings, true)?;
    Ok(adapter)
}
fn set_permission(files: &HostedFiles, settings: &Settings, allowed: bool) -> Result<()> {
    let _lock = files.lock_launch()?;
    let before = files.read(HostedRecord::Settings)?.context(INVALID)?;
    ensure!(
        serde_json::from_slice::<Settings>(&before)? == *settings,
        INVALID
    );
    let previous = files.read(HostedRecord::Launch)?;
    let record = Permission {
        protocol: PROTOCOL.into(),
        home: settings.home.clone(),
        adapter: settings.adapter.clone(),
        enabled: allowed,
    };
    files.replace(
        HostedRecord::Launch,
        previous.as_deref(),
        &serde_json::to_vec(&record)?,
    )?;
    ensure!(
        files.read(HostedRecord::Settings)?.as_deref() == Some(&before),
        INVALID
    );
    Ok(())
}
pub fn set_enabled(home: &Path, allowed: bool) -> Result<()> {
    let files = HostedFiles::open(home, false)?.context(INVALID)?;
    let settings: Settings =
        serde_json::from_slice(&files.read(HostedRecord::Settings)?.context(INVALID)?)?;
    set_permission(&files, &settings, allowed)
}
#[derive(Default)]
pub struct LaunchSnapshot {
    pub configured: bool,
    pub disabled: bool,
}
pub fn ordinary_status(home: &Path) -> Result<LaunchSnapshot> {
    let Some(files) = HostedFiles::open(home, false)? else {
        return Ok(LaunchSnapshot::default());
    };
    let Some(bytes) = files.read(HostedRecord::Settings)? else {
        return Ok(LaunchSnapshot::default());
    };
    let settings: Settings = serde_json::from_slice(&bytes)?;
    ensure!(
        settings.protocol == PROTOCOL && &settings.home == files.home_identity(),
        INVALID
    );
    settings.adapter.pin()?;
    Ok(LaunchSnapshot {
        configured: true,
        disabled: !enabled(&files, &settings)?,
    })
}
pub fn verify_selection(
    home: &Path,
    application: &Path,
    native: &Path,
    consumer: &Path,
) -> Result<()> {
    let files = HostedFiles::open(home, false)?.context(INVALID)?;
    let settings: Settings =
        serde_json::from_slice(&files.read(HostedRecord::Settings)?.context(INVALID)?)?;
    ensure!(
        settings.protocol == PROTOCOL
            && &settings.home == files.home_identity()
            && settings.application.path == application.canonicalize()?
            && settings.native.path == native.canonicalize()?
            && settings.consumer.path == consumer.canonicalize()?,
        INVALID
    );
    for image in [
        &settings.application,
        &settings.native,
        &settings.adapter,
        &settings.consumer,
    ] {
        image.pin()?;
    }
    Ok(())
}
pub fn verify_stopped(home: &Path) -> Result<()> {
    if let Some(files) = HostedFiles::open(home, false)? {
        require_stopped(files.read(HostedRecord::Active)?.as_deref())?;
    }
    Ok(())
}
async fn finish(
    result: Result<io::Result<()>, tokio::task::JoinError>,
    child: &mut Child,
) -> Result<i32> {
    if let Err(error) = result
        .context("原 App stdio 转发任务失败")
        .and_then(|r| r.map_err(Into::into))
    {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(error);
    }
    let status = child.wait().await?;
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)))
}
async fn inspect_spawned(
    child: &mut Child,
    parent: &UnixProcess,
    image: &Image,
) -> Result<UnixProcess> {
    let pid = child.id().context(INVALID)?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        parent.verify()?;
        ensure!(child.try_wait()?.is_none(), "原生子进程已退出");
        match UnixProcess::inspect(pid) {
            Ok(process) if image.matches(&process) => {
                process.verify_child_of(parent)?;
                return Ok(process);
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) => {}
            Err(error) => return Err(error.into()),
        }
        ensure!(tokio::time::Instant::now() < deadline, INVALID);
        // Observe the one already spawned process across exec. Never spawn or replay it.
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
pub async fn run_selected(arguments: Vec<OsString>) -> Result<i32> {
    let executable = std::env::current_exe()?.canonicalize()?;
    let home = executable.ancestors().nth(4).context(INVALID)?;
    run(home, arguments).await
}
pub async fn run(home: &Path, arguments: Vec<OsString>) -> Result<i32> {
    let files = Arc::new(HostedFiles::open(home, false)?.context(INVALID)?);
    let settings_bytes = files.read(HostedRecord::Settings)?.context(INVALID)?;
    let settings: Settings = serde_json::from_slice(&settings_bytes)?;
    ensure!(
        settings.protocol == PROTOCOL && &settings.home == files.home_identity(),
        INVALID
    );
    let _pins = [&settings.application, &settings.native, &settings.adapter]
        .into_iter()
        .map(Image::pin)
        .collect::<Result<Vec<_>>>()?;
    let _adapter = files.verify_adapter(&settings.adapter.path)?;
    let adapter = UnixProcess::current()?;
    ensure!(settings.adapter.matches(&adapter), INVALID);
    if app_server_arguments(&arguments).is_none() || auxiliary_arguments(&arguments) {
        let status = Command::new(&settings.native.path)
            .args(arguments)
            .env("CODEX_HOME", home)
            .env_remove("CODEX_CLI_PATH")
            .status()
            .await?;
        return Ok(status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)));
    }
    ensure!(
        stdio_arguments(&arguments),
        "Hosted 只承接原 App 的 stdio 运行参数"
    );
    let _lock = files.lock()?;
    let previous = files.read(HostedRecord::Active)?;
    require_stopped(previous.as_deref())?;
    let parent = UnixProcess::inspect(adapter.parent_pid)?;
    let (app, host) = match UnixProcess::inspect(parent.parent_pid) {
        Ok(app) if settings.application.matches(&app) => {
            parent.verify_child_of(&app)?;
            bridge_platform::codex_hosted_unix::application::verify_utility(
                &settings.application.path,
                &parent,
            )?;
            (app, Some(parent))
        }
        _ => {
            ensure!(settings.application.matches(&parent), INVALID);
            (parent, None)
        }
    };
    adapter.verify_child_of(host.as_ref().unwrap_or(&app))?;
    if !enabled(&files, &settings)? {
        // A saved launch override must remain a transparent native entry after revocation.
        let status = Command::new(&settings.native.path)
            .args(arguments)
            .env("CODEX_HOME", home)
            .env_remove("CODEX_CLI_PATH")
            .status()
            .await?;
        return Ok(status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)));
    }
    let _consumer = settings.consumer.pin()?;
    let mut child = Command::new(&settings.native.path)
        .args(arguments)
        .env("CODEX_HOME", home)
        .env_remove("CODEX_CLI_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let native = inspect_spawned(&mut child, &adapter, &settings.native).await?;
    let processes = ProcessChain {
        app,
        host,
        adapter,
        native,
    };
    processes.verify(&settings)?;
    let input = child.stdout.take().context(INVALID)?;
    let output = child.stdin.take().context(INVALID)?;
    let (host, control) = StdioHost::new(home.canonicalize()?, processes.native.pid, true);
    let mut forward =
        tokio::spawn(host.forward(tokio::io::stdin(), tokio::io::stdout(), input, output));
    let identity = tokio::select! {result = &mut forward => return finish(result, &mut child).await,
    identity = control.wait_for_ready(Duration::from_secs(60)) => identity};
    let identity = match identity {
        Ok(value) => value,
        Err(_) => return finish(forward.await, &mut child).await,
    };
    let endpoint = home
        .join("bridge-rust-hosted")
        .join(format!("control-{}.sock", uuid::Uuid::new_v4()));
    let listener = match (|| {
        ensure!(
            endpoint.as_os_str().as_bytes().len() < 100,
            "Hosted 私有端点路径过长"
        );
        Ok::<_, anyhow::Error>(UnixListener::bind(&endpoint)?)
    })() {
        Ok(listener) => listener,
        Err(_) => return finish(forward.await, &mut child).await,
    };
    let active = Active {
        protocol: PROTOCOL.into(),
        settings,
        identity,
        processes,
        endpoint: endpoint.clone(),
        token: format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ),
    };
    let bytes = match serde_json::to_vec(&active) {
        Ok(bytes) => bytes,
        Err(_) => {
            drop(listener);
            let _ = std::fs::remove_file(endpoint);
            return finish(forward.await, &mut child).await;
        }
    };
    let publish = (|| {
        std::fs::set_permissions(&endpoint, std::fs::Permissions::from_mode(0o600))?;
        active.processes.verify(&active.settings)?;
        socket_metadata(&files, &endpoint)?;
        ensure!(
            files.read(HostedRecord::Settings)?.as_deref() == Some(&settings_bytes),
            INVALID
        );
        files.replace(HostedRecord::Active, previous.as_deref(), &bytes)
    })();
    if publish.is_err() {
        drop(listener);
        let _ = std::fs::remove_file(endpoint);
        return finish(forward.await, &mut child).await;
    }
    let mut connections = JoinSet::new();
    let mut state = control.state.clone();
    let mut heartbeat = tokio::time::interval(Duration::from_millis(250));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result = loop {
        tokio::select! {
            result = &mut forward => break Some(result),
            _ = heartbeat.tick() => {if !enabled(&files, &active.settings).unwrap_or(false) {break None;}},
            changed = state.changed() => {if changed.is_err() || state.borrow().as_ref() != Some(&active.identity) {break None;}},
            _ = connections.join_next(), if !connections.is_empty() => {},
            connected = listener.accept() => {
                let Ok((connected, _)) = connected else {break None;};
                if connections.len() >= 6 {continue;}
                let Ok(peer) = inspect_peer(connected.as_fd()) else {continue;};
                if !active.settings.consumer.matches(&peer) {continue;}
                let Ok(descriptor) = connected.as_fd().try_clone_to_owned() else {continue;};
                let endpoint = HostedEndpoint {files: files.clone(), record: active.clone(), settings: settings_bytes.clone(), bytes: bytes.clone()};
                let control = control.clone(); let identity = active.identity.clone(); let token = active.token.clone();
                connections.spawn(async move {serve_admitted(connected, control, identity, &token, move || {
                    endpoint.verify().map_err(|_| io::Error::other(INVALID))?; verify_peer(descriptor.as_fd(), &peer)
                }).await});
            }
        }
    };
    drop(listener);
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    let _ = files.remove_active(&bytes);
    let _ = std::fs::remove_file(endpoint);
    let result = match result {
        Some(result) => result,
        None => forward.await,
    };
    finish(result, &mut child).await
}
