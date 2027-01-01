use super::*;
use crate::hosted::windows::HostedEndpoint;
use bridge_domain::{HostedProcessIdentity, HostedRuntimeIdentity, RuntimeEndpointIdentity};
use bridge_platform::{HostedProcess, ProcessSnapshot};

const INVALID: &str = "无法核验原 App 的同一 Hosted writer";
fn process(value: &ProcessSnapshot) -> Result<DaemonProcessIdentity, AppServerError> {
    Ok(DaemonProcessIdentity {
        pid: value.pid,
        creation_token: value.creation_time_100ns.to_string(),
        image: canonical_windows_path(&value.image_path)?,
        user_identity: value.user_sid.clone(),
    })
}
fn ancestor(value: &HostedProcess) -> Result<HostedProcessIdentity, AppServerError> {
    Ok(HostedProcessIdentity {
        process: process(&value.process)?,
        parent_pid: value.parent_pid,
    })
}
fn owner(endpoint: &HostedEndpoint) -> Result<RuntimeOwnerIdentity, AppServerError> {
    endpoint
        .verify()
        .map_err(|_| AppServerError::NotSent(INVALID.into()))?;
    let identity = endpoint.identity();
    let chain = endpoint.processes();
    let native = process(&chain.native.process)?;
    let owner = RuntimeOwnerIdentity {
        codex_home: canonical_windows_path(&identity.home)?,
        selected_executable: native.image.clone(),
        selected_version: identity.version.clone(),
        daemon: native,
        socket: RuntimeEndpointIdentity::Hosted {
            hosted: Box::new(HostedRuntimeIdentity {
                generation: identity.generation,
                record_path: canonical_windows_path(&endpoint.record_path())?,
                pipe_name: endpoint.pipe_name().to_owned(),
                home_object_id: endpoint.home_identity().object_id.clone(),
                app: ancestor(&chain.app)?,
                host: chain.host.as_ref().map(ancestor).transpose()?,
                adapter: ancestor(&chain.adapter)?,
                native_parent_pid: chain.native.parent_pid,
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
    Ok(endpoint
        .processes()
        .native
        .process
        .image_path
        .canonicalize()?)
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
