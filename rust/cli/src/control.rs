use anyhow::{Context, Result, bail, ensure};
use bridge_gateway::{RemoteLibraryFactory, RunningGateway};
use bridge_storage::Directory;
use bridge_transport::{HelperArtifact, SshRemoteLibraryFactory};
use rustix::{
    fs::{FlockOperation, flock},
    io::Errno,
    process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

pub(crate) mod access;
pub(crate) mod cloud;

pub const WORKER: &str = "_CMB_CLI_WORKER";
const LOCK_FILE: &str = "cli-service.lock";
const STATUS_FILE: &str = "cli-service.json";
const MAX_STATUS_BYTES: u64 = 16 * 1024;

fn remote_library_factory_for_executable(
    executable: &Path,
) -> Option<Arc<dyn RemoteLibraryFactory>> {
    let helper = HelperArtifact::for_package(executable).ok()?;
    Some(Arc::new(SshRemoteLibraryFactory::from_artifact(helper)))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub instance_id: Uuid,
    pub pid: u32,
    pub urls: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProcessIdentity {
    uid: u32,
    executable_device: u64,
    executable_inode: u64,
    start_time: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ServiceRecord {
    status: Status,
    process: ProcessIdentity,
}

fn lock_file(directory: &Directory) -> Result<File> {
    private_lock(&directory.root().join(LOCK_FILE))
}

pub(crate) fn private_lock(path: &Path) -> Result<File> {
    if let Ok(metadata) = fs::symlink_metadata(path) {
        ensure!(metadata.file_type().is_file(), "拒绝非普通服务锁文件");
    }
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    let file = options.open(path)?;
    verify_private_file(&file)?;
    Ok(file)
}

fn verify_private_file(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.nlink() == 1,
        "服务控制文件不是独立普通文件"
    );
    ensure!(
        metadata.uid() == rustix::process::geteuid().as_raw(),
        "服务控制文件属于其他用户"
    );
    ensure!(metadata.mode() & 0o077 == 0, "服务控制文件权限必须为 0600");
    Ok(())
}

fn status_path(directory: &Directory) -> std::path::PathBuf {
    directory.root().join(STATUS_FILE)
}

fn process_identity(pid: u32) -> Result<ProcessIdentity> {
    let process = format!("/proc/{pid}");
    let metadata = fs::metadata(&process).context("无法核验服务进程")?;
    let executable = fs::metadata(format!("{process}/exe"))?;
    let stat = fs::read_to_string(format!("{process}/stat"))?;
    let fields = stat
        .get(stat.rfind(')').context("服务进程状态无效")? + 1..)
        .context("服务进程状态无效")?
        .split_whitespace()
        .collect::<Vec<_>>();
    let start_time = fields
        .get(19)
        .context("服务进程启动时间缺失")?
        .parse::<u64>()?;
    Ok(ProcessIdentity {
        uid: metadata.uid(),
        executable_device: executable.dev(),
        executable_inode: executable.ino(),
        start_time,
    })
}

fn read_record(directory: &Directory) -> Result<Option<ServiceRecord>> {
    let path = status_path(directory);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(metadata.file_type().is_file(), "拒绝非普通服务状态文件");
    ensure!(metadata.len() <= MAX_STATUS_BYTES, "服务状态文件过大");
    let file = File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    verify_private_file(&file)?;
    let record: ServiceRecord = serde_json::from_reader(file).context("服务状态文件损坏")?;
    Ok(Some(record))
}

fn verify_record(record: ServiceRecord) -> Result<Status> {
    let pid = record.status.pid;
    ensure!(pid != 0, "服务进程 PID 无效");
    let actual = process_identity(pid)?;
    ensure!(actual == record.process, "服务进程身份已变化");
    let current = fs::metadata("/proc/self/exe")?;
    ensure!(
        record.process.uid == rustix::process::geteuid().as_raw(),
        "服务进程用户不匹配"
    );
    ensure!(
        record.process.executable_device == current.dev()
            && record.process.executable_inode == current.ino(),
        "服务程序已变化，请使用启动时的 bridge-cli 停止旧实例"
    );
    Ok(record.status)
}

fn service_state(directory: &Directory) -> Result<(bool, Option<ServiceRecord>)> {
    let lock = lock_file(directory)?;
    match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {
            flock(&lock, FlockOperation::Unlock)?;
            Ok((false, None))
        }
        Err(error) if error == Errno::WOULDBLOCK => Ok((true, read_record(directory)?)),
        Err(error) => Err(error.into()),
    }
}

fn write_record(directory: &Directory, record: &ServiceRecord) -> Result<()> {
    let path = status_path(directory);
    let temporary = directory
        .root()
        .join(format!(".cli-service-{}.tmp", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    let mut file = options.open(&temporary)?;
    let result = (|| -> Result<()> {
        file.write_all(&serde_json::to_vec(record)?)?;
        file.sync_all()?;
        fs::rename(&temporary, &path)?;
        File::open(directory.root())?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn remove_record(directory: &Directory, instance: Uuid) -> Result<()> {
    if let Some(record) = read_record(directory)?
        && record.status.instance_id == instance
    {
        fs::remove_file(status_path(directory))?;
    }
    Ok(())
}

struct RecordGuard {
    directory: Directory,
    instance: Uuid,
}

impl Drop for RecordGuard {
    fn drop(&mut self) {
        let _ = remove_record(&self.directory, self.instance);
    }
}

pub async fn status(directory: &Directory) -> Result<Option<Status>> {
    let (locked, record) = service_state(directory)?;
    if !locked {
        return Ok(None);
    }
    record.map(verify_record).transpose()
}

pub async fn start(directory: &Directory) -> Result<Status> {
    if let Some(current) = status(directory).await? {
        return Ok(current);
    }
    directory.read()?;
    let lock = lock_file(directory)?;
    let spawn = match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {
            flock(&lock, FlockOperation::Unlock)?;
            true
        }
        Err(error) if error == Errno::WOULDBLOCK => false,
        Err(error) => return Err(error.into()),
    };
    let mut child = if spawn {
        Some(
            Command::new("/proc/self/exe")
                .env(WORKER, "1")
                .current_dir("/")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        )
    } else {
        None
    };
    let mut child_exit = None;
    for _ in 0..250 {
        if let Some(current) = status(directory).await? {
            if let Some(mut child) = child.take() {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            return Ok(current);
        }
        if let Some(worker) = child.as_mut()
            && let Some(exit) = worker.try_wait()?
        {
            child_exit = Some(exit);
            child = None;
        }
        if let Some(exit) = child_exit {
            let (locked, _) = service_state(directory)?;
            if !locked {
                bail!("启动失败，请检查端口、局域网地址和资料锁：{exit}");
            }
        }
        sleep(Duration::from_millis(40)).await;
    }
    bail!("网关启动超时，请刷新状态")
}

fn signal_service(directory: &Directory, expected: Uuid, signal: Signal) -> Result<()> {
    let (locked, record) = service_state(directory)?;
    ensure!(locked, "网关已停止");
    let record = record.context("无法确认服务进程状态")?;
    ensure!(
        record.status.instance_id == expected,
        "实例已变化，请刷新状态"
    );
    let pid = i32::try_from(record.status.pid)?;
    let pid = Pid::from_raw(pid).context("服务进程 PID 无效")?;
    let pidfd =
        pidfd_open(pid, PidfdFlags::empty()).context("当前 Linux 内核不支持安全的服务控制")?;
    let (still_locked, current) = service_state(directory)?;
    ensure!(still_locked, "网关已停止");
    let current = current.context("无法确认服务进程状态")?;
    ensure!(current == record, "实例已变化，请刷新状态");
    verify_record(current)?;
    pidfd_send_signal(&pidfd, signal).context("无法安全地通知服务进程")
}

pub async fn stop(directory: &Directory, expected: Uuid) -> Result<()> {
    signal_service(directory, expected, Signal::TERM)?;
    timeout(Duration::from_secs(10), async {
        loop {
            let (locked, current) = service_state(directory)?;
            if !locked {
                return Ok::<_, anyhow::Error>(());
            }
            if let Some(current) = current
                && current.status.instance_id != expected
            {
                bail!("服务实例已变化，请刷新状态");
            }
            sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .context("停止网关超时")??;
    Ok(())
}

pub async fn run(directory: Directory) -> Result<()> {
    let lock = lock_file(&directory)?;
    flock(&lock, FlockOperation::NonBlockingLockExclusive).context("后台网关服务已在运行")?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut access_requested =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())?;
    let _ = fs::remove_file(status_path(&directory));
    let remote_library_factory = std::env::current_exe()
        .ok()
        .and_then(|executable| remote_library_factory_for_executable(&executable));
    let mut gateway =
        RunningGateway::start_with_remote_library_factory(&directory, remote_library_factory)
            .await?;
    let mut accounts = cloud::Accounts::open(&directory, &gateway).ok();
    let status: Status = serde_json::from_value(gateway.status())?;
    let process = process_identity(status.pid)?;
    let record = ServiceRecord { status, process };
    write_record(&directory, &record)?;
    let guard = RecordGuard {
        directory,
        instance: record.status.instance_id,
    };
    loop {
        tokio::select! {
            result = gateway.wait() => return result,
            _ = terminate.recv() => break,
            Some(()) = access_requested.recv() => {
                if access::process(&guard.directory, &gateway, accounts.as_mut()).await.is_err() {
                    eprintln!("控制台请求未完成，请刷新状态");
                }
            }
        }
    }
    if let Some(accounts) = accounts {
        accounts.close().await;
    }
    gateway.stop().await
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use anyhow::Result;
    use sha2::{Digest, Sha256};

    #[test]
    fn remote_factory_uses_only_a_pinned_sibling_package_resource() -> Result<()> {
        let root = tempfile::tempdir()?;
        let executable = root.path().join("bridge-cli");
        std::fs::write(&executable, b"synthetic cli")?;
        let target = bridge_transport::HelperTarget::packaged()?;
        let resource = root
            .path()
            .join("resources/remote")
            .join(target.resource_name());
        std::fs::create_dir_all(&resource)?;

        assert!(remote_library_factory_for_executable(&executable).is_none());

        let helper = b"synthetic helper";
        let digest = format!("{:x}", Sha256::digest(helper));
        std::fs::write(resource.join("bridge-remote"), helper)?;
        std::fs::write(
            resource.join("bridge-remote.manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "formatVersion":1,
                "version":env!("CARGO_PKG_VERSION"),
                "platform":"linux",
                "architecture":target.architecture(),
                "executable":"bridge-remote",
                "sha256":digest,
                "size":helper.len()
            }))?,
        )?;
        assert!(remote_library_factory_for_executable(&executable).is_some());

        std::fs::write(resource.join("bridge-remote"), b"changed helper")?;
        assert!(remote_library_factory_for_executable(&executable).is_none());
        Ok(())
    }
}
