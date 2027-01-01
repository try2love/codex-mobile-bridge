//! Only the foreground terminal handles the password. The worker receives
//! reviewed identities, and reads the corresponding Linux Secret Service item.
use super::{
    Authority, Device,
    account::{self, CloudProfile, Credential},
    connect,
};
use crate::RunningGateway;
use anyhow::{Context, Result, ensure};
use rustls_platform_verifier::BuilderVerifierExt;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command, task::JoinHandle, time::timeout};
use tokio_rustls::rustls::ClientConfig;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()?)
}

// Keep the checked file open through exec. The helper receives only the one
// authorized VNT grant on stdin. No search through PATH or a user setting.
fn packaged_helper(executable: &Path) -> Result<(File, PathBuf)> {
    let base = executable.parent().context("缺少 CLI 安装目录")?;
    let root = base.join("resources/vnt");
    ensure!(root.canonicalize()? == root, "VNT 资源目录无效");
    let open = |name: &str| -> Result<File> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join(name))?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.nlink() == 1
                && metadata.mode() & 0o022 == 0
                && metadata.uid() == executable.metadata()?.uid(),
            "VNT 文件权限无效"
        );
        Ok(file)
    };
    let mut digest = String::new();
    open("bridge-vnt.sha256")?
        .take(66)
        .read_to_string(&mut digest)?;
    let mut file = open("bridge-vnt")?;
    let meta = file.metadata()?;
    ensure!(
        meta.mode() & 0o6111 == 0o111 && meta.len() <= 128 * 1024 * 1024,
        "VNT 文件无效"
    );
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    ensure!(
        digest.trim_end() == hex::encode(hash.finalize()),
        "VNT 摘要不匹配"
    );
    let path = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    Ok((file, path))
}

#[cfg(test)]
#[test]
fn vnt_helper_is_pinned_to_the_reviewed_package_file() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir()?;
    let dir = root.path().join("resources/vnt");
    std::fs::create_dir_all(&dir)?;
    let cli = root.path().join("bridge-cli");
    let helper = dir.join("bridge-vnt");
    std::fs::write(&cli, b"cli")?;
    std::fs::write(&helper, b"fixture")?;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(
        dir.join("bridge-vnt.sha256"),
        hex::encode(Sha256::digest(b"fixture")),
    )?;
    let (_pinned, path) = packaged_helper(&cli)?;
    std::fs::rename(&helper, dir.join("previous"))?;
    std::fs::write(&helper, b"changed")?;
    assert_eq!(std::fs::read(path)?, b"fixture");
    assert!(packaged_helper(&cli).is_err());
    std::fs::remove_file(&helper)?;
    symlink(dir.join("previous"), helper)?;
    assert!(packaged_helper(&cli).is_err());
    Ok(())
}

fn vault_command(profile: &CloudProfile, action: &str) -> Result<Command> {
    profile.validate()?;
    let scope = hex::encode(Sha256::digest(serde_json::to_vec(profile)?));
    let mut command = Command::new("/usr/bin/secret-tool");
    command.arg(action);
    if action == "store" {
        command.arg("--label=Codex Mobile Bridge (Linux Web)");
    }
    command
        .args(["application", "codex-mobile-bridge", "cloud-web", &scope])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

async fn load(profile: &CloudProfile) -> Result<Credential> {
    let result = timeout(
        Duration::from_secs(10),
        vault_command(profile, "lookup")?.output(),
    )
    .await??;
    let raw = Zeroizing::new(result.stdout);
    ensure!(
        result.status.success() && raw.len() <= 16384,
        "无法读取系统密钥环"
    );
    let secret: Credential = serde_json::from_slice(&raw).context("云凭据格式无效")?;
    ensure!(&secret.profile == profile, "云凭据身份不匹配");
    Ok(secret)
}

async fn save(secret: &Credential) -> Result<()> {
    let raw = Zeroizing::new(serde_json::to_vec(secret)?);
    let mut child = vault_command(&secret.profile, "store")?
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let status = timeout(Duration::from_secs(10), async {
        child
            .stdin
            .take()
            .context("无法连接系统密钥环")?
            .write_all(&raw)
            .await?;
        Ok::<_, anyhow::Error>(child.wait().await?)
    })
    .await??;
    ensure!(status.success(), "无法写入系统密钥环");
    let verified = load(&secret.profile).await?;
    ensure!(
        Zeroizing::new(serde_json::to_vec(&verified)?) == raw,
        "密钥环回读不匹配"
    );
    Ok(())
}

pub struct CloudRegistration {
    secret: Credential,
    access: Zeroizing<String>,
    client: reqwest::Client,
}

#[must_use]
pub enum CloudEnrollment {
    Confirmed,
    PreviousLogoutUnconfirmed,
}

impl CloudRegistration {
    pub async fn login(origin: &str, login: &str, password: &str) -> Result<Self> {
        packaged_helper(&std::env::current_exe()?).context("请使用含 VNT 组件的 CLI 安装包")?;
        let client = client()?;
        let (profile, access) = account::login(&client, origin, login, password)
            .await
            .map_err(|_| anyhow::anyhow!("云登录未确认，请核对 HTTPS 地址、账号和网页接入能力"))?;
        Ok(Self {
            secret: Credential::new(profile),
            access,
            client,
        })
    }

    pub fn profile(&self) -> &CloudProfile {
        &self.secret.profile
    }

    pub async fn save_new_key(&self) -> Result<()> {
        save(&self.secret)
            .await
            .context("请安装 libsecret-tools 并解锁系统密钥环")
    }

    pub async fn reuse_device(&mut self, old: &CloudProfile) -> Result<()> {
        let profile = self.profile();
        ensure!(
            old.origin == profile.origin
                && old.web_origin == profile.web_origin
                && old.account_id == profile.account_id,
            "账号或服务已变化，请核对后重新操作"
        );
        self.secret = load(old)
            .await
            .context("原设备密钥不可用，请核对系统密钥环")?;
        Ok(())
    }

    pub async fn cancel(self) -> Result<()> {
        account::logout(&self.client, &self.profile().origin, &self.access).await
    }

    pub async fn finish(mut self) -> Result<CloudEnrollment> {
        let previous = Zeroizing::new(std::mem::take(&mut self.secret.access_token));
        self.secret
            .register(&self.client, &self.access)
            .await
            .map_err(|_| anyhow::anyhow!("云设备登记结果未知，请核对账号目录后手动重新登录"))?;
        save(&self.secret)
            .await
            .context("设备已登记，请核对系统密钥环后重新登录")?;

        // Re-enrollment moves the device to the new session. Retire the old
        // login only after the replacement credentials have been read back.
        if !previous.is_empty()
            && previous.as_str() != self.access.as_str()
            && account::logout(&self.client, &self.profile().origin, &previous)
                .await
                .is_err()
        {
            return Ok(CloudEnrollment::PreviousLogoutUnconfirmed);
        }
        Ok(CloudEnrollment::Confirmed)
    }
}

impl CloudProfile {
    pub async fn logout(&self) -> Result<()> {
        let mut secret = load(self).await?;
        let token = Zeroizing::new(std::mem::take(&mut secret.access_token));
        zeroize::Zeroize::zeroize(&mut secret.device_token);
        save(&secret).await?;
        if !token.is_empty() {
            account::logout(&client()?, &self.origin, &token)
                .await
                .map_err(|_| anyhow::anyhow!("本机已退出，云端退出回执未确认"))?;
        }
        Ok(())
    }
}

pub struct CloudConnection {
    online: Arc<AtomicBool>,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl CloudConnection {
    pub fn state(&self) -> &'static str {
        if self.task.is_finished() {
            "unavailable"
        } else if self.online.load(Ordering::Acquire) {
            "online"
        } else {
            "connecting"
        }
    }

    pub async fn close(mut self) {
        self.cancel.cancel();
        let _ = (&mut self.task).await;
    }
}

impl Drop for CloudConnection {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl RunningGateway {
    pub fn cloud_web(&self, profile: CloudProfile) -> Result<CloudConnection> {
        ensure!(self.is_running(), "网关已退出");
        profile.validate()?;
        let service = self.cloud_entry.clone();
        let online = Arc::new(AtomicBool::new(false));
        let cancel = service.shutdown.child_token();
        let stop = cancel.clone();
        let state = online.clone();
        let worker = async move {
            let executable = std::env::current_exe()?;
            let tls = Arc::new(
                ClientConfig::builder()
                    .with_platform_verifier()?
                    .with_no_client_auth(),
            );
            let client = client()?;
            let mut retry = 1;
            loop {
                let (pinned, helper) = packaged_helper(&executable)?;
                let mut secret = load(&profile).await?;
                ensure!(!secret.device_token.is_empty(), "请重新登录云账号");
                let authority = Arc::new(Authority {
                    origin: profile.origin.clone(),
                    web_origin: profile.web_origin.clone(),
                    device: Device {
                        id: profile.gateway_id,
                        account_id: profile.account_id,
                        device_token: std::mem::take(&mut secret.device_token),
                    },
                    helper,
                    _helper_file: Some(pinned),
                    tls: tls.clone(),
                    client: client.clone(),
                    router: crate::api::router(service.clone()),
                    service: service.clone(),
                    online: state.clone(),
                    generation: service.shutdown.child_token(),
                    streams: Arc::new(tokio::sync::Semaphore::new(64)),
                });
                drop(secret);
                let result = connect(authority).await;
                if state.swap(false, Ordering::AcqRel) {
                    retry = 1;
                }
                let Err(error) = result else {
                    return Ok::<(), anyhow::Error>(());
                };
                if let Some(tokio_tungstenite::tungstenite::Error::Http(response)) =
                    error.downcast_ref()
                    && matches!(response.status().as_u16(), 401 | 403 | 426)
                {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_secs(retry)).await;
                retry = (retry * 2).min(30);
            }
        };
        let task = tokio::spawn(async move {
            tokio::select! { biased; _ = stop.cancelled() => (), _ = worker => () }
        });
        Ok(CloudConnection {
            online,
            cancel,
            task,
        })
    }
}
