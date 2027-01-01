//! One foreground console at a time can ask the verified worker to update its
//! live access book. Only a digest crosses the process boundary for pairing.
use super::{private_lock, signal_service, status, verify_private_file};
use anyhow::{Context, Result, bail, ensure};
use bridge_gateway::{AuthDevicesCommand, IpAccessPolicy, Pairing, PairingProof, RunningGateway};
use bridge_storage::{Directory, replace};
use rustix::{
    fs::{FlockOperation, OFlags, flock},
    process::Signal,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const LOCK: &str = "cli-access.lock";
const REQUEST: &str = "cli-access-request.json";
const REPLY: &str = "cli-access-reply.json";
const MAX_BYTES: u64 = 256 * 1024;
const DEADLINE: Duration = Duration::from_secs(8);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) enum Operation {
    Cloud(super::cloud::Action),
    Harness(bridge_gateway::HarnessCommand),
    Hook(bridge_gateway::HookEvent),
    HookResult(Uuid),
    HookStatus,
    HookEnabled(bool),
    SshHosts {
        digest: String,
    },
    Devices(AuthDevicesCommand),
    Policy {
        expected: IpAccessPolicy,
        next: IpAccessPolicy,
    },
    Pair(PairingProof),
    PairStatus(Uuid),
    CancelPair(Uuid),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    instance: Uuid,
    request: Uuid,
    started: u64,
    operation: Operation,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    instance: Uuid,
    request: Uuid,
    result: Result<Value, String>,
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let file = match File::options()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    verify_private_file(&file)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "设备管理记录过大");
    Ok(Some(
        serde_json::from_slice(&bytes).context("设备管理记录无效")?,
    ))
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

struct Files<'a>(&'a Directory);

impl Drop for Files<'_> {
    fn drop(&mut self) {
        for name in [REQUEST, REPLY] {
            let _ = fs::remove_file(self.0.root().join(name));
        }
    }
}

pub(crate) async fn send(
    directory: &Directory,
    instance: Uuid,
    operation: Operation,
) -> Result<Value> {
    let lock = private_lock(&directory.root().join(LOCK))?;
    // A status poll from a second console can briefly hold the lock. Wait
    // before publishing a request, never after the worker has accepted it.
    timeout(Duration::from_secs(1), async {
        loop {
            match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => return Ok::<_, anyhow::Error>(()),
                Err(rustix::io::Errno::WOULDBLOCK) => sleep(Duration::from_millis(35)).await,
                Err(error) => return Err(error.into()),
            }
        }
    })
    .await
    .context("另一控制台正在管理设备，请稍后重试")??;
    ensure!(
        status(directory)
            .await?
            .is_some_and(|s| s.instance_id == instance),
        "网关实例已变化"
    );
    let _cleanup = Files(directory);
    let request = Uuid::new_v4();
    let command = Request {
        instance,
        request,
        operation,
        started: now()?,
    };
    let encoded = serde_json::to_vec(&command)?;
    ensure!(encoded.len() as u64 <= MAX_BYTES, "设备管理请求过大");
    replace(&directory.root().join(REQUEST), &encoded)?;
    signal_service(directory, instance, Signal::USR1)?;
    // Poll the reply only. Never submit a write a second time after a lost reply.
    let path = directory.root().join(REPLY);
    timeout(DEADLINE, async {
        loop {
            if let Some(reply) = read::<Reply>(&path)?
                && reply.request == request
                && reply.instance == instance
            {
                ensure!(
                    status(directory)
                        .await?
                        .is_some_and(|s| s.instance_id == instance),
                    "网关实例已变化"
                );
                return reply.result.map_err(anyhow::Error::msg);
            }
            sleep(Duration::from_millis(35)).await;
        }
    })
    .await
    .context("操作结果未确认，请刷新状态")?
}

async fn execute(
    directory: &Directory,
    gateway: &RunningGateway,
    operation: Operation,
    accounts: Option<&mut super::cloud::Accounts>,
) -> Result<Value> {
    match operation {
        Operation::Cloud(action) => {
            accounts
                .context("请检查云账号记录及文件权限")?
                .execute(directory, gateway, action)
                .await
        }
        Operation::Harness(command) => gateway.harness(command),
        Operation::Hook(event) => {
            ensure!(crate::hook::installed(directory)?);
            timeout(Duration::from_secs(3), gateway.antigravity_hook(event)).await?
        }
        Operation::HookResult(ticket) => {
            ensure!(crate::hook::installed(directory)?);
            timeout(
                Duration::from_secs(3),
                gateway.antigravity_hook_result(ticket),
            )
            .await?
        }
        Operation::HookStatus => Ok(json!({"enabled":crate::hook::installed(directory)?})),
        Operation::HookEnabled(enabled) => {
            ensure!(
                !enabled || gateway.antigravity_enabled(),
                "请先在本机工作台启用 Antigravity 历史"
            );
            crate::hook::set_enabled(directory, enabled)?;
            gateway.reset_antigravity_hooks().await;
            Ok(json!({"enabled":enabled}))
        }
        Operation::SshHosts { digest } => gateway.managed_ssh_hosts(&digest).await,
        Operation::Devices(AuthDevicesCommand::Save { .. }) => bail!("请先刷新 IP 规则"),
        Operation::Devices(command @ AuthDevicesCommand::Usage { .. }) => {
            let usage = gateway.auth_devices(command)?;
            Ok(json!({"bytes":usage["totalBytes"], "reused":usage["totalReusedBytes"]}))
        }
        Operation::Devices(command) => gateway.auth_devices(command),
        Operation::Policy { expected, next } => {
            // All control actions run serially in the worker. Keep proxy trust
            // out of the direct-IP editor, even for a hand-crafted request.
            let state = gateway.auth_devices(AuthDevicesCommand::List)?;
            ensure!(
                state["policy"] == json!(expected),
                "规则已变化，请刷新后再保存"
            );
            ensure!(
                next.trusted_proxies == expected.trusted_proxies,
                "不能修改代理设置"
            );
            gateway.auth_devices(AuthDevicesCommand::Save { policy: next })
        }
        Operation::Pair(proof) => gateway.register_pairing(proof),
        Operation::PairStatus(id) => gateway.pairing(Pairing::Status { ids: vec![id] }),
        Operation::CancelPair(id) => gateway.pairing(Pairing::Revoke { id }),
    }
}

pub(super) async fn process(
    directory: &Directory,
    gateway: &RunningGateway,
    accounts: Option<&mut super::cloud::Accounts>,
) -> Result<()> {
    let path = directory.root().join(REQUEST);
    let claimed = directory.root().join("cli-access-processing.json");
    match fs::rename(&path, &claimed) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let request = read::<Request>(&claimed);
    fs::remove_file(&claimed)?;
    let command = request?.context("设备管理请求已失效")?;
    let lock = private_lock(&directory.root().join(LOCK))?;
    ensure!(
        flock(&lock, FlockOperation::NonBlockingLockExclusive)
            == Err(rustix::io::Errno::WOULDBLOCK),
        "设备管理控制台已离开"
    );
    ensure!(
        command.instance == gateway.instance()
            && !command.request.is_nil()
            && now()?
                .checked_sub(command.started)
                .is_some_and(|age| age < DEADLINE.as_secs()),
        "设备管理请求已失效"
    );
    let reply = Reply {
        instance: command.instance,
        request: command.request,
        result: execute(directory, gateway, command.operation, accounts)
            .await
            .map_err(|error| error.to_string()),
    };
    let bytes = serde_json::to_vec(&reply)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "设备状态过大");
    replace(&directory.root().join(REPLY), &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_storage::Profile;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[tokio::test]
    async fn only_current_private_requests_from_an_attached_console_run_once() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let home = root.path().join("codex");
        fs::create_dir(&home)?;
        directory.initialize(&Profile::new(home, 0, "test-console-password")?)?;
        let gateway = RunningGateway::start(&directory).await?;
        let path = directory.root().join(REQUEST);
        let reply = directory.root().join(REPLY);
        let instance = gateway.instance();
        let request = Uuid::new_v4();
        let write = |instance, started| -> Result<()> {
            replace(
                &path,
                &serde_json::to_vec(&Request {
                    instance,
                    request,
                    started,
                    operation: Operation::Devices(AuthDevicesCommand::List),
                })?,
            )
        };
        write(instance, now()?)?;
        assert!(process(&directory, &gateway, None).await.is_err());
        let lock = private_lock(&directory.root().join(LOCK))?;
        flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
        write(Uuid::new_v4(), now()?)?;
        assert!(process(&directory, &gateway, None).await.is_err());
        write(instance, now()? - DEADLINE.as_secs())?;
        assert!(process(&directory, &gateway, None).await.is_err());
        write(instance, now()?)?;
        let other = root.path().join("outside");
        fs::rename(&path, &other)?;
        symlink(&other, &path)?;
        assert!(process(&directory, &gateway, None).await.is_err());
        fs::hard_link(&other, &path)?;
        assert!(process(&directory, &gateway, None).await.is_err());
        write(instance, now()?)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(process(&directory, &gateway, None).await.is_err());
        assert!(!reply.exists());
        write(instance, now()?)?;
        process(&directory, &gateway, None).await?;
        let result = read::<Reply>(&reply)?.context("missing device reply")?;
        assert_eq!((result.instance, result.request), (instance, request));
        assert_eq!(result.result.unwrap()["sessions"], json!([]));
        fs::remove_file(&reply)?;
        process(&directory, &gateway, None).await?;
        assert!(!reply.exists());
        let (proof, _) = PairingProof::prepare("http://192.168.42.1:8787");
        assert!(
            execute(&directory, &gateway, Operation::Pair(proof), None)
                .await
                .is_err()
        );
        gateway.stop().await
    }
}
