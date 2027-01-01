//! Archive downloads and the per-user Windows installer require distinct
//! publisher authorizations. The WebView can select only opaque candidates.
mod cache;
mod catalog;
mod source;
#[cfg(test)]
mod tests;

use crate::verified_path::read_verified_file;
use anyhow::{Context, Result, bail, ensure};
use bridge_providers::updates::Version;
use bridge_storage::Directory;
use cache::Cache;
use catalog::{Channel, Release, Target};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use source::Source;
use std::path::Path;
use tauri::{AppHandle, Emitter};
use tokio::sync::{Mutex, watch};
use uuid::Uuid;

const CURRENT: &str = env!("BRIDGE_PRODUCT_VERSION");
const STALE: &str = "版本列表已刷新，请重新选择。";
const BUSY: &str = "请等待当前更新操作完成。";

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum HistoryRequest {
    List {},
    Select { id: Uuid },
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum CacheRequest {
    List {},
    Delete { ids: Vec<String> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckRequest {
    channel: Channel,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DownloadRequest {
    candidate_id: Uuid,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Skips {
    stable: Option<String>,
    preview: Option<String>,
}

impl Skips {
    fn read(root: &Path) -> Result<Self> {
        match read_verified_file(
            &root.join("desktop-update-skips.json"),
            None,
            4096,
            "更新偏好",
        )? {
            Some(bytes) => Ok(serde_json::from_slice(&bytes).context("更新偏好无效。")?),
            None => Ok(Self::default()),
        }
    }

    fn channel(&mut self, channel: Channel) -> &mut Option<String> {
        match channel {
            Channel::Stable => &mut self.stable,
            Channel::Preview => &mut self.preview,
        }
    }
}

struct Candidate {
    id: Uuid,
    release: Release,
    installer: Option<Release>,
    selected: bool,
    channel: Channel,
}

#[derive(Default)]
struct Session {
    history: Vec<Release>,
    candidate: Option<Candidate>,
}

pub(crate) struct Updates {
    current: Version,
    key: Vec<u8>,
    source: Source,
    session: Mutex<Session>,
    status: watch::Sender<Value>,
}

fn status(channel: Channel, state: &str) -> Value {
    let supported = Target::host().is_some();
    json!({"supported":supported, "current":CURRENT, "channel":channel,
        "state":if supported { state } else { "unsupported" }, "canInstall":false})
}

impl Updates {
    pub(crate) fn new() -> Result<Self> {
        let current = Version::parse(CURRENT)?;
        let initial = status(Channel::for_version(&current), "idle");
        Ok(Self {
            current,
            key: catalog::release_key()?,
            source: Source::default(),
            session: Mutex::default(),
            status: watch::channel(initial).0,
        })
    }

    pub(crate) fn snapshot(&self) -> Value {
        self.status.borrow().clone()
    }

    fn publish(&self, app: Option<&AppHandle>, update: Value) -> Value {
        self.status.send_replace(update.clone());
        if let Some(app) = app {
            let _ = app.emit_to("main", "bridge:events", json!({"update":update}));
        }
        update
    }

    pub(crate) async fn action(
        &self,
        directory: &Directory,
        app: Option<&AppHandle>,
        action: &str,
        value: Value,
    ) -> Result<Value> {
        let target = Target::host().context("此系统暂无应用内更新包。")?;
        if action == "updateCache" {
            let request = serde_json::from_value(value).context("更新缓存请求无效。")?;
            return self.cache_action(directory, app, target, request).await;
        }
        let mut session = self.session.try_lock().context(BUSY)?;
        let channel = Channel::for_version(&self.current);
        let (channel, selected) = match action {
            "updateVersions" => match serde_json::from_value(value).context("历史版本请求无效。")?
            {
                HistoryRequest::List {} => {
                    session.history.clear();
                    if session.candidate.as_ref().is_some_and(|item| item.selected) {
                        session.candidate = None;
                        self.publish(app, status(channel, "idle"));
                    }
                    session.history = self.source.releases(target).await?;
                    let releases: Vec<_> = session.history.iter().map(Release::summary).collect();
                    return Ok(
                        json!({"current":CURRENT,"platform":target.platform,"arch":target.arch,"releases":releases}),
                    );
                }
                HistoryRequest::Select { id } => {
                    let release = session
                        .history
                        .iter()
                        .find(|item| item.id == id)
                        .context(STALE)?;
                    (release.channel, Some(release.clone()))
                }
            },
            "checkUpdate" => {
                let request: CheckRequest =
                    serde_json::from_value(value).context("更新渠道无效。")?;
                (request.channel, None)
            }
            "skipUpdate" => return self.skip(directory, app, &session, value),
            "downloadUpdate" => {
                let candidate = self.selected(&session, value)?;
                return self
                    .download(directory, app, target, &candidate.release)
                    .await;
            }
            #[cfg(windows)]
            "installUpdate" => {
                let candidate = self.selected(&session, value)?;
                let setup = candidate.installer.as_ref().context("此版本只允许下载。")?;
                let app = app.context("请在本机主窗口确认安装。")?;
                let result = self.install_windows(directory, app, target, setup).await?;
                if result["state"] == "installer-handoff" {
                    session.candidate = None;
                }
                return Ok(result);
            }
            _ => bail!("桌面预览包仅支持校验下载。"),
        };
        session.candidate = None;
        self.publish(app, status(channel, "checking"));
        let result = self
            .choose(directory.root(), target, channel, selected)
            .await;
        match result {
            Ok((candidate, update)) => {
                session.candidate = candidate;
                Ok(self.publish(app, update))
            }
            Err(error) => {
                let mut failed = status(channel, "error");
                failed["message"] = json!(error.to_string());
                self.publish(app, failed);
                Err(error)
            }
        }
    }

    fn skip(
        &self,
        directory: &Directory,
        app: Option<&AppHandle>,
        session: &Session,
        value: Value,
    ) -> Result<Value> {
        ensure!(value.is_null(), "跳过更新请求无效。");
        let candidate = session
            .candidate
            .as_ref()
            .filter(|item| !item.selected)
            .context(STALE)?;
        let _lock = directory.lock()?;
        let mut skips = Skips::read(directory.root())?;
        *skips.channel(candidate.channel) = Some(candidate.release.version.clone());
        bridge_storage::replace(
            &directory.root().join("desktop-update-skips.json"),
            &serde_json::to_vec(&skips)?,
        )?;
        let mut update = self.snapshot();
        update["state"] = json!("skipped");
        update["skipped"] = json!(true);
        Ok(self.publish(app, update))
    }

    fn selected<'a>(&self, session: &'a Session, value: Value) -> Result<&'a Candidate> {
        let request: DownloadRequest = serde_json::from_value(value).context("下载请求无效。")?;
        let candidate = session
            .candidate
            .as_ref()
            .filter(|item| item.id == request.candidate_id)
            .context(STALE)?;
        ensure!(self.snapshot()["state"] != "skipped", STALE);
        Ok(candidate)
    }

    async fn download(
        &self,
        directory: &Directory,
        app: Option<&AppHandle>,
        target: Target,
        release: &Release,
    ) -> Result<Value> {
        let mut update = self.snapshot();
        update["state"] = json!("downloading");
        update["total"] = json!(release.archive.size);
        update["received"] = json!(0);
        update["path"] = Value::Null;
        update["message"] = Value::Null;
        let cache = Cache::open(directory.root(), target, true)?.context("无法打开下载缓存。")?;
        self.publish(app, update.clone());
        let result = self
            .source
            .download(release, cache, |received| {
                let mut progress = update.clone();
                progress["received"] = json!(received);
                self.publish(app, progress);
            })
            .await;
        match result {
            Ok(path) => {
                update["state"] = json!("downloaded");
                update["path"] = json!(path);
                update["received"] = update["total"].clone();
            }
            Err(error) => {
                update["state"] = json!("error");
                update["message"] = json!(error.to_string());
                self.publish(app, update);
                return Err(error);
            }
        }
        Ok(self.publish(app, update))
    }

    #[cfg(windows)]
    async fn install_windows(
        &self,
        directory: &Directory,
        app: &AppHandle,
        target: Target,
        setup: &Release,
    ) -> Result<Value> {
        use bridge_platform::windows_install::Registration;
        ensure!(
            cfg!(feature = "installed-windows-package"),
            "请选择已登记的 Windows 安装包。"
        );
        let registration =
            tokio::task::spawn_blocking(|| Registration::running_desktop(CURRENT)).await??;
        let version = &setup.version;
        let name = &setup.archive.name;
        let (title, text, open, cancel) = if directory.desktop_language()? == "en" {
            (
                "Open Windows installer?",
                format!(
                    "{CURRENT} → {version}\n{name}\n\nSave your work and close the desktop app before confirming in Setup. Setup keeps a backup of the current installation."
                ),
                "Download and open",
                "Cancel",
            )
        } else {
            (
                "打开 Windows 安装器？",
                format!(
                    "{CURRENT} → {version}\n{name}\n\n请保存工作并退出桌面应用，再在安装器里确认。安装器会备份当前版本。"
                ),
                "下载并打开",
                "取消",
            )
        };
        if !crate::confirmation::ask(app, title, text, open, cancel).await? {
            return Ok(self.snapshot());
        }
        let mut update = self.download(directory, Some(app), target, setup).await?;
        let path = Path::new(update["path"].as_str().context(STALE)?);
        // Launch is synchronous so shutdown cannot leave a detached task
        // which starts an installer after the window has gone away.
        if let Err(error) =
            registration.start_upgrade(path, setup.archive.size, &setup.archive.sha256)
        {
            update["state"] = json!("error");
            update["message"] = json!(error.to_string());
            self.publish(Some(app), update);
            return Err(error);
        }
        update["state"] = json!("installer-handoff");
        update["candidateId"] = Value::Null;
        Ok(self.publish(Some(app), update))
    }

    async fn choose(
        &self,
        root: &Path,
        target: Target,
        channel: Channel,
        selected: Option<Release>,
    ) -> Result<(Option<Candidate>, Value)> {
        let history = selected.is_some();
        let release = if let Some(release) = selected {
            release
        } else {
            let releases = self.source.releases(target).await?;
            let mut matching = releases.into_iter().filter(|item| {
                item.channel == channel || channel == Channel::Preview && !self.current.stable()
            });
            let Some(latest) = matching.next() else {
                let mut empty = status(channel, "idle");
                empty["message"] = json!("此渠道暂无适用于此电脑的安装包。");
                return Ok((None, empty));
            };
            if latest.key <= self.current {
                return Ok((None, status(channel, "current")));
            }
            latest
        };
        let notes = self.source.verify(&release, &self.key).await?;
        let installer = if release.installer.is_some() && registered_installation().await {
            Some(self.source.verify_installer(&release, &self.key).await?)
        } else {
            None
        };
        let skipped =
            !history && Skips::read(root)?.channel(channel).as_ref() == Some(&release.version);
        let id = Uuid::new_v4();
        let mut update = status(channel, "available");
        update["version"] = json!(release.version);
        update["candidateId"] = json!(id);
        update["selected"] = json!(history);
        update["manualInstall"] = json!(true);
        update["canDownload"] = json!(true);
        if let Some(setup) = &installer {
            update["canInstall"] = json!(true);
            update["installerName"] = json!(setup.archive.name);
        }
        update["notes"] = json!(notes);
        update["skipped"] = json!(skipped);
        Ok((
            Some(Candidate {
                id,
                release,
                installer,
                selected: history,
                channel,
            }),
            update,
        ))
    }

    async fn cache_action(
        &self,
        directory: &Directory,
        app: Option<&AppHandle>,
        target: Target,
        request: CacheRequest,
    ) -> Result<Value> {
        let cache = Cache::open(directory.root(), target, false)?;
        let CacheRequest::Delete { ids } = request else {
            return match cache {
                Some(cache) => cache.list(),
                None => Ok(json!({"entries":[], "totalBytes":0})),
            };
        };
        let session = self.session.try_lock().context(BUSY)?;
        let cache = cache.context("下载缓存已变化，请刷新后重试。")?;
        let count = ids.len();
        let clears_path = session.candidate.as_ref().is_some_and(|item| {
            std::iter::once(&item.release)
                .chain(item.installer.iter())
                .any(|release| {
                    let id = Cache::id(release);
                    ids.contains(&id)
                        && self.snapshot()["path"]
                            .as_str()
                            .is_some_and(|path| Path::new(path).ends_with(&id))
                })
        });
        let selection = cache.select(ids)?;
        let english = directory.desktop_language()? == "en";
        let confirmed = confirm_delete(
            app.context("请在本机主窗口确认删除。")?,
            count,
            selection.bytes,
            english,
        )
        .await?;
        if confirmed {
            let _lock = directory.lock()?;
            let deleted = cache.delete(&selection);
            if clears_path {
                let mut update = self.snapshot();
                if update["path"].is_string() {
                    update["path"] = Value::Null;
                    update["state"] = json!("available");
                    self.publish(app, update);
                }
            }
            deleted?;
        }
        let mut result = cache.list()?;
        result["cancelled"] = json!(!confirmed);
        result["deleted"] = json!(if confirmed { count } else { 0 });
        Ok(result)
    }
}

async fn registered_installation() -> bool {
    #[cfg(all(windows, feature = "installed-windows-package"))]
    {
        tokio::task::spawn_blocking(|| {
            bridge_platform::windows_install::Registration::running_desktop(CURRENT).is_ok()
        })
        .await
        .unwrap_or(false)
    }
    #[cfg(not(all(windows, feature = "installed-windows-package")))]
    false
}

async fn confirm_delete(app: &AppHandle, count: usize, bytes: u64, english: bool) -> Result<bool> {
    let size = bytes as f64 / (1024.0 * 1024.0);
    let (title, prompt, cancel, delete) = if english {
        (
            "Update downloads",
            format!("Delete {count} downloaded packages ({size:.2} MiB)?"),
            "Cancel",
            "Delete downloads",
        )
    } else {
        (
            "更新下载缓存",
            format!("确认删除所选的 {count} 个更新包，释放 {size:.2} MiB？"),
            "取消",
            "删除所选缓存",
        )
    };
    crate::confirmation::ask(app, title, prompt, delete, cancel).await
}
