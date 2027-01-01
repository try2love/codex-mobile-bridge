use super::*;
#[cfg(unix)]
use crate::hosted::unix::HostedEndpoint;
#[cfg(windows)]
use crate::hosted::windows::HostedEndpoint;
use bridge_domain::{HostedProcessIdentity, HostedRuntimeIdentity, RuntimeEndpointIdentity};
#[cfg(unix)]
use bridge_platform::codex_hosted_unix::UnixProcess;
#[cfg(windows)]
use bridge_platform::{HostedProcess, ProcessSnapshot};

const INVALID: &str = "无法核验原 App 的同一 Hosted writer";
#[cfg(windows)]
fn process(value: &ProcessSnapshot) -> Result<DaemonProcessIdentity, AppServerError> {
    Ok(DaemonProcessIdentity {
        pid: value.pid,
        creation_token: value.creation_time_100ns.to_string(),
        image: canonical_windows_path(&value.image_path)?,
        user_identity: value.user_sid.clone(),
    })
}
#[cfg(windows)]
fn ancestor(value: &HostedProcess) -> Result<HostedProcessIdentity, AppServerError> {
    Ok(HostedProcessIdentity {
        process: process(&value.process)?,
        parent_pid: value.parent_pid,
    })
}
#[cfg(unix)]
fn process(value: &UnixProcess) -> Result<DaemonProcessIdentity, AppServerError> {
    Ok(DaemonProcessIdentity {
        pid: value.pid,
        creation_token: value.start_token.to_string(),
        image: canonical_path(&value.image_path)?,
        user_identity: format!("uid:{}:{}", value.uid, value.process_domain),
    })
}
#[cfg(unix)]
fn ancestor(value: &UnixProcess) -> Result<HostedProcessIdentity, AppServerError> {
    Ok(HostedProcessIdentity {
        process: process(value)?,
        parent_pid: value.parent_pid,
    })
}
fn canonical_path(path: &Path) -> Result<CanonicalPath, AppServerError> {
    #[cfg(windows)]
    {
        canonical_windows_path(path)
    }
    #[cfg(unix)]
    {
        CanonicalPath::new(
            path.to_str()
                .ok_or_else(|| AppServerError::NotSent(INVALID.into()))?,
            PathFlavor::Posix,
        )
        .map_err(|_| AppServerError::NotSent(INVALID.into()))
    }
}
fn owner(endpoint: &HostedEndpoint) -> Result<RuntimeOwnerIdentity, AppServerError> {
    endpoint
        .verify()
        .map_err(|_| AppServerError::NotSent(INVALID.into()))?;
    let identity = endpoint.identity();
    let chain = endpoint.processes();
    #[cfg(windows)]
    let (native, app, host, adapter, native_parent_pid, pipe_name) = (
        process(&chain.native.process)?,
        ancestor(&chain.app)?,
        chain.host.as_ref().map(ancestor).transpose()?,
        ancestor(&chain.adapter)?,
        chain.native.parent_pid,
        endpoint.pipe_name().to_owned(),
    );
    #[cfg(unix)]
    let (native, app, host, adapter, native_parent_pid, pipe_name) = (
        process(&chain.native)?,
        ancestor(&chain.app)?,
        chain.host.as_ref().map(ancestor).transpose()?,
        ancestor(&chain.adapter)?,
        chain.native.parent_pid,
        endpoint
            .pipe_name()
            .map_err(|_| AppServerError::NotSent(INVALID.into()))?
            .to_owned(),
    );
    let owner = RuntimeOwnerIdentity {
        codex_home: canonical_path(&identity.home)?,
        selected_executable: native.image.clone(),
        selected_version: identity.version.clone(),
        daemon: native,
        socket: RuntimeEndpointIdentity::Hosted {
            hosted: Box::new(HostedRuntimeIdentity {
                generation: identity.generation,
                record_path: canonical_path(&endpoint.record_path())?,
                pipe_name,
                home_object_id: endpoint.home_identity().object_id.clone(),
                app,
                host,
                adapter,
                native_parent_pid,
            }),
        },
    };
    owner
        .validate()
        .map_err(|error| AppServerError::NotSent(error.to_string()))?;
    Ok(owner)
}
pub(super) fn discover(home: &Path) -> Result<LocalRuntime> {
    let home = home.canonicalize().context(INVALID)?;
    let endpoint =
        HostedEndpoint::discover(&home)?.context("原 App 尚未提供已核验的 Rust Hosted 连接")?;
    let expected = owner(&endpoint)?;
    Ok(LocalRuntime {
        executable: chain_executable(&endpoint)?,
        socket_path: home.join("app-server-control/app-server-control.sock"),
        home,
        endpoint: LocalEndpoint::Hosted(Box::new(expected)),
    })
}
fn chain_executable(endpoint: &HostedEndpoint) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        Ok(endpoint
            .processes()
            .native
            .process
            .image_path
            .canonicalize()?)
    }
    #[cfg(unix)]
    {
        Ok(endpoint.processes().native.image_path.canonicalize()?)
    }
}
fn current(
    runtime: &LocalRuntime,
    expected: &RuntimeOwnerIdentity,
) -> Result<HostedEndpoint, AppServerError> {
    let endpoint = HostedEndpoint::discover(&runtime.home)
        .map_err(|_| AppServerError::NotSent(INVALID.into()))?
        .ok_or_else(|| AppServerError::NotSent(INVALID.into()))?;
    if &owner(&endpoint)? != expected {
        return Err(AppServerError::NotSent(
            "原 App Hosted 进程、目录或启动代次已变化".into(),
        ));
    }
    Ok(endpoint)
}
pub(super) async fn connect(
    runtime: &LocalRuntime,
    expected: &RuntimeOwnerIdentity,
    timeout: Duration,
) -> Result<ConnectedRuntime, AppServerError> {
    let endpoint = current(runtime, expected)?;
    let client = endpoint
        .connect(timeout)
        .await
        .map_err(|_| AppServerError::NotSent(INVALID.into()))?;
    if let Err(error) = verify(runtime, &client, expected, expected) {
        client.close().await;
        return Err(error);
    }
    Ok(ConnectedRuntime {
        client,
        owner: Some(expected.clone()),
    })
}
pub(super) fn verify(
    runtime: &LocalRuntime,
    client: &AppServerClient,
    selected: &RuntimeOwnerIdentity,
    expected: &RuntimeOwnerIdentity,
) -> Result<(), AppServerError> {
    if selected != expected || !client.is_connected() {
        return Err(AppServerError::NotSent(INVALID.into()));
    }
    let identity = client
        .hosted_identity()
        .ok_or_else(|| AppServerError::NotSent(INVALID.into()))?;
    let endpoint = current(runtime, expected)?;
    if endpoint.identity() != identity {
        return Err(AppServerError::NotSent(INVALID.into()));
    }
    Ok(())
}
