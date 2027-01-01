//! App-owned Windows provider host. No Gateway or general management commands
//! are exposed here; all control uses the original App's one native stdio child.
use super::{
    HostedIdentity, StdioHost,
    client::HostedClient,
    control::{PROTOCOL, serve_admitted},
};
use crate::app_server::{AppServerClient, current_server_version, matches_server_process};
use anyhow::{Context, Result, ensure};
use bridge_platform::{
    HostedFiles, HostedProcessChain, HostedRecord, LocalDirectoryIdentity, create_hosted_pipe,
    hosted_pipe_name, inspect_hosted_client, inspect_hosted_process, open_hosted_pipe,
    pin_hosted_image,
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::File,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    task::JoinSet,
};

const INVALID: &str = "Hosted Desktop 原生归属或私有资料已变化";
mod component;
mod ordinary;
pub use component::HostedComponent;
pub const COMPONENT_PROTOCOL: &str = PROTOCOL;
pub use ordinary::{
    LaunchSnapshot, ordinary_status, prepare_ordinary, register_ordinary, release_ordinary,
    run_selected, verify_ordinary_selection, verify_ordinary_stopped,
};
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    protocol: String,
    home: LocalDirectoryIdentity,
    application: PathBuf,
    native: PathBuf,
    adapter: PathBuf,
    consumer: PathBuf,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Active {
    protocol: String,
    settings: Settings,
    identity: HostedIdentity,
    processes: HostedProcessChain,
    endpoint: String,
    token: String,
}
pub struct HostedEndpoint {
    files: Arc<HostedFiles>,
    record: Active,
    settings: Vec<u8>,
    bytes: Vec<u8>,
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
        let record: Active = serde_json::from_slice(&bytes).context(INVALID)?;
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
    pub fn processes(&self) -> &HostedProcessChain {
        &self.record.processes
    }
    pub fn home_identity(&self) -> &LocalDirectoryIdentity {
        self.files.home_identity()
    }
    pub fn record_path(&self) -> PathBuf {
        self.files.record_path(HostedRecord::Active)
    }
    pub(crate) fn pipe_name(&self) -> &str {
        &self.record.endpoint
    }
    pub fn verify(&self) -> Result<()> {
        ensure!(
            ordinary::control_enabled(&self.files, &self.record.settings)?,
            "Hosted Desktop 接管已解除或尚未完成登记"
        );
        self.files.verify()?;
        let config: Settings = serde_json::from_slice(&self.settings).context(INVALID)?;
        let record = &self.record;
        ensure!(
            self.files.read(HostedRecord::Settings)?.as_deref() == Some(&self.settings)
                && self.files.read(HostedRecord::Active)?.as_deref() == Some(&self.bytes),
            "Hosted Desktop 私有记录已变化"
        );
        ensure!(
            record.protocol == PROTOCOL
                && config.protocol == PROTOCOL
                && config == record.settings
                && &config.home == self.files.home_identity(),
            "Hosted Desktop 协议、设置或资料身份不一致"
        );
        ensure!(
            config.application == record.processes.app.process.image_path.canonicalize()?
                && config.native == record.processes.native.process.image_path.canonicalize()?
                && config.adapter == record.processes.adapter.process.image_path.canonicalize()?,
            "Hosted Desktop 的原 App、启动器或原生映像不一致"
        );
        ensure!(
            record.identity.native_pid == record.processes.native.process.pid
                && !record.identity.generation.is_nil()
                && record.token.len() == 64
                && record.token.bytes().all(|b| b.is_ascii_hexdigit())
                && current_server_version(&record.identity.server_info)
                    == Some(record.identity.version.as_str()),
            "Hosted Desktop 原生协议、代次或令牌无效"
        );
        ensure!(
            bridge_platform::verified_path::directory_identity(&record.identity.home)?
                == config.home,
            "Hosted Desktop 初始化资料目录对象不一致"
        );
        let actual_home = record.identity.server_info["codexHome"]
            .as_str()
            .context(INVALID)?;
        ensure!(
            bridge_platform::verified_path::directory_identity(Path::new(actual_home))?
                == config.home,
            "Hosted Desktop 原生回执资料目录对象不一致"
        );
        record.processes.verify()?;
        Ok(())
    }
    pub async fn connect(&self, timeout: Duration) -> Result<AppServerClient> {
        self.verify()?;
        let stream = open_hosted_pipe(
            &self.record.endpoint,
            &self.record.processes.adapter.process,
        )?;
        self.verify()?;
        let client = HostedClient::connect_admitted(
            stream,
            self.record.identity.clone(),
            &self.record.token,
            timeout,
        )
        .await?;
        let client = AppServerClient::from_hosted(client);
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
                matches_server_process(&proof, self.record.processes.native.process.pid),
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

/// This prepares only a private candidate. It does not change shortcuts,
/// registration, the original installation, CODEX_CLI_PATH, or a running App.
pub fn prepare(
    home: &Path,
    application: &Path,
    native: &Path,
    adapter: &Path,
    consumer: &Path,
) -> Result<()> {
    let _environment = bridge_platform::CodexLaunchEnvironment::open()?;
    let files = HostedFiles::open(home, true)?.context(INVALID)?;
    let _lock = files.lock()?;
    store_settings(&files, application, native, adapter, consumer)
}

fn store_settings(
    files: &HostedFiles,
    application: &Path,
    native: &Path,
    adapter: &Path,
    consumer: &Path,
) -> Result<()> {
    require_stopped(files.read(HostedRecord::Active)?.as_deref())?;
    let paths = [application, native, adapter, consumer].map(Path::canonicalize);
    let [application, native, adapter, consumer] = paths;
    let (application, native, adapter, consumer) = (application?, native?, adapter?, consumer?);
    let _images = [&application, &native, &adapter, &consumer]
        .map(|path| pin_hosted_image(path))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    let settings = Settings {
        protocol: PROTOCOL.into(),
        home: files.home_identity().clone(),
        application,
        native,
        adapter,
        consumer,
    };
    let previous = files.read(HostedRecord::Settings)?;
    files.replace(
        HostedRecord::Settings,
        previous.as_deref(),
        &serde_json::to_vec(&settings)?,
    )
}
fn require_stopped(bytes: Option<&[u8]>) -> Result<()> {
    let Some(bytes) = bytes else {
        return Ok(());
    };
    let old: Active = serde_json::from_slice(bytes).context(INVALID)?;
    ensure!(old.protocol == PROTOCOL, INVALID);
    for process in [
        &old.processes.app,
        &old.processes.adapter,
        &old.processes.native,
    ]
    .into_iter()
    .chain(old.processes.host.iter())
    {
        ensure!(
            !bridge_platform::process_generation_matches(
                process.process.pid,
                &process.process.creation_time_100ns.to_string(),
                None
            )?,
            "上一代 Hosted Desktop 尚未完整退出"
        );
    }
    Ok(())
}
// The desktop supplies configuration both before and after the subcommand.
// Only classify the invocation here. The native process receives the original argv.
fn app_server_arguments(mut args: &[OsString]) -> Option<&[OsString]> {
    while let Some((flag, rest)) = args.split_first() {
        if flag == "app-server" {
            return Some(rest);
        }
        args = after_config(flag, rest)?;
    }
    None
}

fn after_config<'a>(flag: &OsString, rest: &'a [OsString]) -> Option<&'a [OsString]> {
    let (setting, remaining) = match flag.to_str()? {
        "-c" | "--config" => {
            let (value, args) = rest.split_first()?;
            (value.to_str()?, args)
        }
        other => (other.strip_prefix("--config=")?, rest),
    };
    let (key, _) = setting.split_once('=')?;
    (!key.trim().is_empty() && !key.starts_with('-')).then_some(remaining)
}

fn stdio_arguments(arguments: &[OsString]) -> bool {
    let Some(mut args) = app_server_arguments(arguments) else {
        return false;
    };
    let mut listen = false;
    while let Some((flag, rest)) = args.split_first() {
        args = match flag.to_str() {
            Some("--analytics-default-enabled") => rest,
            Some("--listen" | "--listen=stdio://") if !listen => {
                listen = true;
                if flag == "--listen" {
                    let Some((address, args)) = rest.split_first() else {
                        return false;
                    };
                    if address != "stdio://" {
                        return false;
                    }
                    args
                } else {
                    rest
                }
            }
            _ => match after_config(flag, rest) {
                Some(remaining) => remaining,
                None => return false,
            },
        };
    }
    true
}
fn app_chain(
    settings: &Settings,
) -> Result<(
    bridge_platform::HostedProcess,
    Option<bridge_platform::HostedProcess>,
    bridge_platform::HostedProcess,
)> {
    let adapter = inspect_hosted_process(std::process::id())?;
    ensure!(
        adapter.process.image_path.canonicalize()? == settings.adapter,
        "Rust Hosted 启动器映像与准备记录不一致"
    );
    let parent = inspect_hosted_process(adapter.parent_pid)?;
    ensure!(
        parent.process.image_path.canonicalize()? == settings.application,
        "Rust Hosted 父进程不是已选原 App"
    );
    let ancestor = inspect_hosted_process(parent.parent_pid)
        .ok()
        .filter(|process| {
            process
                .process
                .image_path
                .canonicalize()
                .is_ok_and(|path| path == settings.application)
        });
    let (app, host) = match ancestor {
        Some(app) => (app, Some(parent)),
        None => (parent, None),
    };
    Ok((app, host, adapter))
}
async fn reap(child: &mut Child) -> Result<i32> {
    match tokio::time::timeout(Duration::from_secs(10), child.wait()).await {
        Ok(status) => Ok(status?.code().unwrap_or(1)),
        Err(_) => {
            child.kill().await?;
            Ok(child.wait().await?.code().unwrap_or(1))
        }
    }
}
async fn finish_forward(
    result: std::result::Result<io::Result<()>, tokio::task::JoinError>,
    child: &mut Child,
) -> Result<i32> {
    // A forwarding or protocol error must still settle our own child before
    // the executable shuts down its runtime. Never touch the original App.
    let code = reap(child).await;
    result??;
    code
}

pub async fn run(home: &Path, arguments: Vec<OsString>) -> Result<i32> {
    let files = Arc::new(HostedFiles::open(home, false)?.context("尚未准备 Rust Hosted Desktop")?);
    let settings_bytes = files.read(HostedRecord::Settings)?.context(INVALID)?;
    let settings: Settings = serde_json::from_slice(&settings_bytes).context(INVALID)?;
    ensure!(
        settings.protocol == PROTOCOL && &settings.home == files.home_identity(),
        "Rust Hosted 协议或资料目录对象与准备记录不一致"
    );
    let _images: Vec<File> = [
        &settings.application,
        &settings.native,
        &settings.adapter,
        &settings.consumer,
    ]
    .into_iter()
    .map(|path| pin_hosted_image(path))
    .collect::<Result<_>>()?;
    if app_server_arguments(&arguments).is_none() {
        let status = Command::new(&settings.native)
            .args(arguments)
            .env("CODEX_HOME", home)
            .env_remove("CODEX_CLI_PATH")
            .creation_flags(0x0800_0000)
            .status()
            .await?;
        return Ok(status.code().unwrap_or(1));
    }
    ensure!(
        stdio_arguments(&arguments),
        "Hosted Desktop 只承接原 App 的 stdio 运行参数"
    );
    let _lock = files.lock()?;
    let previous = files.read(HostedRecord::Active)?;
    require_stopped(previous.as_deref())?;
    ensure!(
        files.read(HostedRecord::Settings)?.as_deref() == Some(&settings_bytes),
        INVALID
    );
    let (app, app_host, adapter) = app_chain(&settings)?;
    let mut child = Command::new(&settings.native)
        .args(&arguments)
        .env("CODEX_HOME", home)
        .env_remove("CODEX_CLI_PATH")
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let pid = child.id().context(INVALID)?;
    let processes = HostedProcessChain {
        app,
        host: app_host,
        adapter,
        native: inspect_hosted_process(pid)?,
    };
    ensure!(
        processes.native.process.image_path.canonicalize()? == settings.native,
        INVALID
    );
    processes.verify()?;
    let input = child.stdout.take().context(INVALID)?;
    let output = child.stdin.take().context(INVALID)?;
    let (host, control) = StdioHost::new(home.canonicalize()?, pid, true);
    let mut forward =
        tokio::spawn(host.forward(tokio::io::stdin(), tokio::io::stdout(), input, output));
    let identity = tokio::select! {
        result = &mut forward => return finish_forward(result, &mut child).await,
        ready = control.wait_for_ready(Duration::from_secs(60)) => ready,
    };
    let identity = match identity {
        Ok(identity) => identity,
        Err(error) => {
            eprintln!("Rust Hosted 控制身份尚未就绪：{error}");
            return finish_forward(forward.await, &mut child).await;
        }
    };
    let endpoint = hosted_pipe_name();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let active = Active {
        protocol: PROTOCOL.into(),
        settings,
        identity,
        processes,
        endpoint: endpoint.clone(),
        token,
    };
    let active_bytes = serde_json::to_vec(&active)?;
    let publish = (|| {
        active.processes.verify()?;
        ensure!(
            files.read(HostedRecord::Settings)?.as_deref() == Some(&settings_bytes),
            INVALID
        );
        let listener = create_hosted_pipe(&endpoint, true)?;
        files.replace(HostedRecord::Active, previous.as_deref(), &active_bytes)?;
        Ok::<_, anyhow::Error>(listener)
    })();
    let mut listener = match publish {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("Rust Hosted 私有端点无法发布：{error}");
            return finish_forward(forward.await, &mut child).await;
        }
    };
    let mut connections = JoinSet::new();
    let mut state = control.state.clone();
    let mut launch_state = tokio::time::interval(Duration::from_millis(250));
    launch_state.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result = loop {
        tokio::select! {
            result = &mut forward => break Some(result),
            _ = launch_state.tick() => {
                if ordinary::control_released(&files).unwrap_or(true)
                    || files.read(HostedRecord::Settings).ok().flatten().as_deref() != Some(&settings_bytes)
                { break None; }
            },
            changed = state.changed() => {
                if changed.is_err() || state.borrow().as_ref() != Some(&active.identity) { break None; }
            },
            _ = connections.join_next(), if !connections.is_empty() => {},
            connection = listener.connect() => {
                if connection.is_err() { break None; }
                let next = match create_hosted_pipe(&endpoint, false) { Ok(next) => next, Err(_) => break None };
                let connected = std::mem::replace(&mut listener, next);
                let Ok(peer) = inspect_hosted_client(&connected, &active.settings.consumer) else { continue; };
                if connections.len() >= 6 { continue; }
                let endpoint = HostedEndpoint { files: files.clone(), record: active.clone(), settings: settings_bytes.clone(), bytes: active_bytes.clone() };
                let control = control.clone();
                let identity = active.identity.clone();
                let token = active.token.clone();
                connections.spawn(async move {
                    serve_admitted(connected, control, identity, &token, move || {
                        endpoint.verify().map_err(|_| io::Error::other(INVALID))?;
                        let actual = inspect_hosted_process(peer.pid)?;
                        if actual.process != peer { return Err(io::Error::other(INVALID)); }
                        Ok(())
                    }).await
                });
            }
        }
    };
    drop(listener);
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    let _ = files.remove_active(&active_bytes);
    let result = match result {
        Some(result) => result,
        None => forward.await,
    };
    finish_forward(result, &mut child).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_original_stdio_arguments_can_publish_control() {
        for args in [
            vec!["app-server"],
            vec!["app-server", "--analytics-default-enabled"],
            vec!["app-server", "--listen", "stdio://"],
            vec![
                "-c",
                "model=fixture",
                "app-server",
                "--analytics-default-enabled",
                "-c",
                "features.example=false",
            ],
            vec![
                "--config",
                "model=demo",
                "--config=a=b",
                "app-server",
                "--listen=stdio://",
            ],
        ] {
            assert!(stdio_arguments(
                &args.into_iter().map(OsString::from).collect::<Vec<_>>()
            ));
        }
        for args in [
            vec!["app-server", "proxy"],
            vec!["-c", "model=demo", "app-server", "daemon", "start"],
            vec!["-c", "model=demo", "app-server", "proxy"],
            vec!["app-server", "generate-ts"],
            vec!["exec", "app-server"],
            vec!["-c", "app-server"],
            vec!["-c", "--listen=stdio://", "app-server"],
            vec!["-c", "bad", "app-server"],
            vec!["app-server", "--listen=stdio://", "--listen=stdio://"],
            vec![
                "-c",
                "model=demo",
                "app-server",
                "--listen=ws://127.0.0.1:1",
            ],
            vec!["app-server", "--listen=unix:///tmp/other"],
            vec!["app-server", "--listen"],
            vec!["app-server", "--listen", "ws://127.0.0.1:1"],
        ] {
            assert!(!stdio_arguments(
                &args.into_iter().map(OsString::from).collect::<Vec<_>>()
            ));
        }
    }
}
