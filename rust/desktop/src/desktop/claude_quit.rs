//! Original client panel's explicit Claude Desktop quit. There is no current
//! Code/Cowork inventory while disconnected, so require the existing unknown
//! task confirmation in addition to refusing busy Bridge-owned CLI sessions.
use super::{ClaudeRuntimeStatus, ClientProfiles, Console, client_accounts::native};
use crate::verified_path::FileIdentity;
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::ClaudeDesktopTarget;
use bridge_storage::ClientFamily;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, oneshot};
use uuid::Uuid;

#[cfg(test)]
mod tests;

const CHANGED: &str = "Claude 进程已变化，请重新检查后再确认退出";
const BUSY: &str = "有任务运行或等待确认，请先结束任务再关闭或重启客户端";
const TIMED_OUT: &str = "Claude 后台退出入口核验超时，请在电脑端正常退出";
const UNKNOWN: &str = "Claude 退出结果尚未确认，请在电脑端检查任务和保存提示";

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
enum Request {
    #[serde(rename = "claude-quit-preview")]
    Preview {},
    #[serde(rename = "claude-quit-confirm", rename_all = "camelCase")]
    Confirm {
        token: Uuid,
        confirmed: bool,
        acknowledge_unknown: bool,
    },
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    images: Vec<(PathBuf, FileIdentity)>,
    selected: Option<PathBuf>,
    target: ClaudeDesktopTarget,
}

impl Snapshot {
    #[cfg(target_arch = "x86_64")]
    pub(super) fn main_process(&self) -> &bridge_platform::ProcessSnapshot {
        self.target.main_process()
    }

    pub(super) fn read(profiles: &ClientProfiles) -> Result<Self> {
        let installation = native::installed_images(profiles, ClientFamily::Claude)?;
        let mut images = Vec::new();
        let mut target = None;
        for path in installation.paths {
            let identity = native::identity(&path)?.context(CHANGED)?;
            if let Some(current) =
                ClaudeDesktopTarget::inspect(&path).map_err(anyhow::Error::msg)?
            {
                ensure!(
                    target.is_none()
                        && installation
                            .selected
                            .as_ref()
                            .is_none_or(|saved| saved == &path),
                    CHANGED
                );
                target = Some(current);
            }
            ensure!(native::identity(&path)? == Some(identity), CHANGED);
            images.push((path, identity));
        }
        Ok(Self {
            images,
            selected: installation.selected,
            target: target.context(CHANGED)?,
        })
    }
}

struct Review {
    token: Uuid,
    expires: Instant,
    snapshot: Arc<Snapshot>,
}

#[derive(Default)]
pub(super) struct Quit {
    review: Mutex<Option<Review>>,
    // A blocked provider must not accumulate MTA threads or allow a second Invoke.
    worker: Arc<Mutex<()>>,
}

fn idle(status: ClaudeRuntimeStatus) -> bool {
    matches!(
        status,
        ClaudeRuntimeStatus::Idle | ClaudeRuntimeStatus::Interrupted | ClaudeRuntimeStatus::Exited
    )
}

impl Console {
    pub(super) async fn quit_claude(&self, value: Value) -> Result<Value> {
        let command = serde_json::from_value(value).context("Claude 退出请求无效")?;
        let _write = self.acquire_write_gate().await;
        #[cfg(target_arch = "x86_64")]
        ensure!(
            !self.claude_desktop.connected(),
            "请先停用 Claude 桌面连接，再核对任务后退出"
        );
        let mut review = self.claude_quit.review.lock().await;
        let owners = self.claude_live_sessions.clone();
        let tasks_idle = move || {
            owners.try_read().is_ok_and(|sessions| {
                sessions.values().all(|owner| {
                    owner
                        .runtime
                        .try_lock()
                        .is_ok_and(|runtime| idle(runtime.status()))
                })
            })
        };
        let profiles = self.local_profiles();
        let ticket = match command {
            Request::Preview {} => {
                *review = None;
                let snapshot =
                    tokio::task::spawn_blocking(move || Snapshot::read(&profiles)).await?;
                let busy = !tasks_idle();
                if busy || self.claude_quit.worker.try_lock().is_err() {
                    return Ok(json!({"canQuit":false, "busy":true}));
                }
                let Ok(snapshot) = snapshot else {
                    return Ok(json!({"canQuit":false, "busy":false}));
                };
                let token = Uuid::new_v4();
                *review = Some(Review {
                    token,
                    expires: Instant::now() + Duration::from_secs(300),
                    snapshot: Arc::new(snapshot),
                });
                return Ok(
                    json!({"canQuit":true,"busy":false,"requiresUnknownConfirmation":true,"token":token}),
                );
            }
            Request::Confirm {
                token,
                confirmed,
                acknowledge_unknown,
            } => {
                ensure!(
                    confirmed && acknowledge_unknown,
                    "请确认已检查 Claude 任务并保存工作"
                );
                let pending = review.take().context(CHANGED)?;
                ensure!(
                    pending.token == token && Instant::now() < pending.expires,
                    CHANGED
                );
                pending
            }
        };
        drop(review);
        ensure!(tasks_idle(), BUSY);
        let worker = self
            .claude_quit
            .worker
            .clone()
            .try_lock_owned()
            .context(BUSY)?;
        let snapshot = ticket.snapshot.clone();
        let deadline = ticket.expires.min(Instant::now() + Duration::from_secs(8));
        let (tx, mut rx) = oneshot::channel();
        std::thread::Builder::new()
            .name("claude-quit".into())
            .spawn(move || {
                let _worker = worker;
                let mut tx = Some(tx);
                let matches =
                    || Snapshot::read(&profiles).is_ok_and(|current| current == *snapshot);
                let result = if !matches() {
                    Err(CHANGED)
                } else {
                    snapshot.target.request_quit(|| {
                        // Closing the receiver cancels a slow UIA lookup before dispatch.
                        matches()
                            && tasks_idle()
                            && Instant::now() < deadline
                            && tx.take().is_some_and(|sender| sender.send(Ok(())).is_ok())
                    })
                };
                if let Some(sender) = tx {
                    let _ = sender.send(result);
                }
            })?;
        let submitted = match tokio::time::timeout_at(deadline.into(), &mut rx).await {
            Ok(reply) => reply.context(TIMED_OUT)?,
            Err(_) => {
                rx.close();
                rx.try_recv().context(TIMED_OUT)?
            }
        };
        submitted.map_err(anyhow::Error::msg)?;
        let stop = Instant::now() + Duration::from_secs(75);
        loop {
            let snapshot = ticket.snapshot.clone();
            let exited = tokio::task::spawn_blocking(move || snapshot.target.exited()).await?;
            match exited {
                Ok(true) => return self.client_inventory().await,
                Ok(false) if Instant::now() < stop => {
                    tokio::time::sleep(Duration::from_millis(250)).await
                }
                Err(reason) => bail!(reason),
                Ok(false) => bail!(UNKNOWN),
            }
        }
    }
}
