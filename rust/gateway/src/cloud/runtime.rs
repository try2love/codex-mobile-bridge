use super::{Authority, CloudProfile, Device, connect, response_json};
use crate::RunningGateway;
use anyhow::{Context, Result, ensure};
use rustls_platform_verifier::BuilderVerifierExt;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::task::JoinHandle;
use tokio_rustls::rustls::ClientConfig;
use tokio_util::sync::CancellationToken;

pub struct CloudConnection {
    pub(super) online: Arc<AtomicBool>,
    pub(super) cancel: CancellationToken,
    pub(super) task: JoinHandle<()>,
    pub(super) events: Arc<super::mobile::Events>,
}
impl CloudConnection {
    pub fn updates(&self) -> tokio::sync::watch::Receiver<serde_json::Value> {
        self.events.changed.subscribe()
    }
    pub fn pairing_requests(&self) -> Vec<serde_json::Value> {
        let now = time::OffsetDateTime::now_utc().unix_timestamp().max(0) as u64 * 1000;
        let mut values = self.events.pairings.lock().unwrap();
        values.retain(|_, value| {
            value["expires_at_ms"]
                .as_u64()
                .is_some_and(|expires| expires > now)
        });
        values.values().cloned().collect()
    }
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

#[cfg(target_os = "linux")]
use super::linux::packaged_helper;

#[cfg(not(target_os = "linux"))]
fn packaged_helper(executable: &std::path::Path) -> Result<(std::fs::File, PathBuf)> {
    use bridge_platform::verified_path::{directory_identity, is_reparse, read_verified_file};
    use sha2::{Digest, Sha256};
    use std::fs::File;
    let base = executable.parent().context("缺少应用目录")?;
    #[cfg(target_os = "macos")]
    let root = base
        .parent()
        .context("缺少应用资源目录")?
        .join("Resources/vnt");
    #[cfg(not(target_os = "macos"))]
    let root = base.join("resources/vnt");
    let identity = directory_identity(&root)?;
    let digest = read_verified_file(
        &root.join("bridge-vnt.sha256"),
        Some(&identity),
        66,
        "VNT 摘要",
    )?
    .context("缺少 VNT 摘要")?;
    let name = format!("bridge-vnt{}", std::env::consts::EXE_SUFFIX);
    let path = root.join(name);
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(&path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && !is_reparse(&metadata) && metadata.len() <= 128 * 1024 * 1024,
        "VNT 助手文件无效"
    );
    #[cfg(windows)]
    ensure!(
        bridge_platform::verified_path::file_identity(&path, &metadata)?.links == 1,
        "VNT 助手不能使用硬链接"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1
                && metadata.mode() & 0o022 == 0
                && metadata.mode() & 0o6111 == 0o111
                && metadata.uid() == executable.metadata()?.uid(),
            "VNT 助手权限无效"
        );
    }
    ensure!(
        bridge_platform::opened_file_path(&file)?.canonicalize()? == path.canonicalize()?,
        "VNT 助手路径已变化"
    );
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    ensure!(
        std::str::from_utf8(&digest)?.trim_end() == hex::encode(hash.finalize()),
        "VNT 助手摘要不匹配"
    );
    ensure!(directory_identity(&root)? == identity, "VNT 资源目录已变化");
    Ok((file, path))
}

impl RunningGateway {
    /// The saved account and generation are rechecked before each control connection.
    pub fn cloud_saved(
        &self,
        root: PathBuf,
        id: String,
        generation: u64,
        web_revision: u64,
        web_allowed: bool,
    ) -> Result<CloudConnection> {
        ensure!(
            self.is_running()
                && generation > 0
                && id.len() == 64
                && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "云连接身份无效"
        );
        let service = self.cloud_entry.clone();
        let online = Arc::new(AtomicBool::new(false));
        let cancel = service.shutdown.child_token();
        let stop = cancel.clone();
        let state = online.clone();
        let events = Arc::new(super::mobile::Events::default());
        let updates = events.clone();
        let task = tokio::spawn(async move {
            let worker = async {
                let executable = std::env::current_exe()?;
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .https_only(true)
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
                    .timeout(Duration::from_secs(12))
                    .build()?;
                let tls = Arc::new(
                    ClientConfig::builder()
                        .with_platform_verifier()?
                        .with_no_client_auth(),
                );
                let mut retry = 1;
                loop {
                    let root = root.clone();
                    let id = id.clone();
                    let source = root.clone();
                    let profile_id = id.clone();
                    let credential = tokio::task::spawn_blocking(move || {
                        if web_allowed {
                            let web = bridge_storage::cloud::web_access(&root, &id, generation)?;
                            ensure!(
                                web.allowed && web.revision == web_revision,
                                "云网页许可已变化"
                            );
                        }
                        bridge_storage::cloud::gateway_credential(&root, &id, generation)
                    })
                    .await?;
                    let attempt = async {
                        let mut credential = credential?;
                        let caps = response_json(
                            client.get(format!("{}/v1/capabilities", credential.origin)),
                        )
                        .await?;
                        let web = &caps["web_client"];
                        ensure!(
                            (!web_allowed
                                || (web["enabled"] == true
                                    && web["protocol"] == super::PROTOCOL
                                    && caps["transport"]["web"] == true))
                                && caps["transport"]["protocol"] == "vnt-v1"
                                && caps["transport"]["control"] == "bridge-control-v1",
                            "云网页协议不可用"
                        );
                        let profile = CloudProfile {
                            origin: credential.origin.clone(),
                            web_origin: if web_allowed {
                                web["origin"].as_str().context("缺少云网页来源")?.to_owned()
                            } else {
                                credential.origin.clone()
                            },
                            account_id: credential.account_id,
                            gateway_id: credential.gateway_id,
                        };
                        profile.validate()?;
                        let (pinned, helper) = packaged_helper(&executable)?;
                        let authority = Arc::new(Authority {
                            mobile: Some(Arc::new(super::mobile::Authority::new(
                                source,
                                profile_id,
                                generation,
                                &credential,
                                updates.clone(),
                            )?)),
                            web_allowed,
                            origin: profile.origin,
                            web_origin: profile.web_origin,
                            device: Device {
                                id: profile.gateway_id,
                                account_id: profile.account_id,
                                device_token: std::mem::take(&mut *credential.device_token),
                            },
                            helper,
                            _helper_file: Some(pinned),
                            client: client.clone(),
                            tls: tls.clone(),
                            router: crate::api::router(service.clone()),
                            service: service.clone(),
                            online: state.clone(),
                            generation: service.shutdown.child_token(),
                            streams: Arc::new(tokio::sync::Semaphore::new(64)),
                        });
                        connect(authority).await
                    }
                    .await;
                    if state.swap(false, Ordering::AcqRel) {
                        retry = 1;
                    }
                    if attempt.is_ok() {
                        return Ok::<(), anyhow::Error>(());
                    }
                    tokio::time::sleep(Duration::from_secs(retry)).await;
                    retry = (retry * 2).min(30);
                }
            };
            tokio::select! { biased; _ = stop.cancelled() => (), _ = worker => () }
        });
        Ok(CloudConnection {
            online,
            cancel,
            task,
            events,
        })
    }
}
