//! The original controls manage one window-local connection. Enabling prepares
//! the trust directory. Initialization and session control are separate actions.
mod bootstrap;
mod control;
mod mailbox;
#[cfg(test)]
mod tests;

use super::{
    Console,
    claude_quit::Snapshot,
    client_accounts::{desktop_binding, native},
};
use crate::client_profiles::ClientProfiles;
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::{
    LocalDirectoryIdentity, ProcessSnapshot,
    verified_path::{directory_identity, directory_metadata, read_verified_file},
};
use bridge_providers::claude_desktop::{Control, Library, Read};
use bridge_storage::{Directory, Journal};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{OwnedMutexGuard, oneshot},
    task::{JoinHandle, spawn_blocking},
};

const CHANGED: &str = "Claude 应用或配置目录已变化，请重新初始化";
const OFFLINE: &str = "请先在本机初始化 Claude Desktop 连接";
const BUSY: &str = "Claude 正忙，请稍后重试";

fn plain_path(path: &Path) -> Result<PathBuf> {
    let value = path.to_str().context(CHANGED)?;
    let value = value.strip_prefix(r"\\?\").unwrap_or(value);
    ensure!(
        value.as_bytes().get(1) == Some(&b':') && Path::new(value).is_absolute(),
        CHANGED
    );
    Ok(PathBuf::from(value))
}

fn workspace(directory: &Directory) -> Result<PathBuf> {
    let path = plain_path(directory.root())?.join("claude-desktop");
    if directory_metadata(&path)?.is_none() {
        fs::create_dir(&path)?;
    }
    directory_identity(&path)?;
    Ok(path)
}

fn developer_profile(profiles: &ClientProfiles) -> Result<Option<PathBuf>> {
    let roots = profiles.claude_roots(None)?;
    let mut selected = None;
    for path in roots.selectors {
        if roots.third_party.contains(&path) || directory_metadata(&path)?.is_none() {
            continue;
        }
        let id = directory_identity(&path)?;
        let settings = path.join("developer_settings.json");
        if native::identity(&settings)?.is_none() {
            continue;
        }
        let bytes = read_verified_file(&settings, Some(&id), 256 * 1024, "Claude 开发者设置")?
            .context(CHANGED)?;
        let value: Value =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
        if value["allowDevTools"] == true {
            ensure!(
                selected.replace(path).is_none(),
                "Claude 配置来源不明确，请检查本机配置"
            );
        }
    }
    Ok(selected)
}

struct Target {
    profiles: ClientProfiles,
    process: ProcessSnapshot,
    image: crate::verified_path::FileIdentity,
    profile: LocalDirectoryIdentity,
    binding: Option<(&'static str, String)>,
}

impl Target {
    fn capture(profiles: ClientProfiles) -> Result<Self> {
        let app = Snapshot::read(&profiles)
            .context("请先打开一个使用默认配置的 Claude Desktop 主窗口")?;
        let process = app.main_process().clone();
        let image = native::identity(&process.image_path)?.context(CHANGED)?;
        let home =
            developer_profile(&profiles)?.context("请在 Claude 中确认开启开发者模式后重试")?;
        let profile = directory_identity(&home)?;
        let binding = desktop_binding(&profiles);
        Ok(Self {
            profiles,
            process,
            image,
            profile,
            binding,
        })
    }

    fn verify(&self) -> Result<()> {
        let current = Snapshot::read(&self.profiles).context(CHANGED)?;
        let profile = developer_profile(&self.profiles)?.context(CHANGED)?;
        ensure!(
            current.main_process() == &self.process
                && native::identity(&self.process.image_path)? == Some(self.image)
                && directory_identity(&profile)? == self.profile
                && desktop_binding(&self.profiles) == self.binding,
            CHANGED
        );
        Ok(())
    }
}

enum Request {
    Read(Read),
    Control {
        command: Control,
        receipts: Arc<Journal>,
        // Transfer the gate to the worker. Cancelling the caller must never
        // unblock account switching during a submitted native operation.
        _gate: Option<OwnedMutexGuard<()>>,
    },
}

struct Query {
    request: Request,
    response: oneshot::Sender<Result<Value>>,
}

#[derive(Default)]
struct Flags {
    cancelled: AtomicBool,
    connected: AtomicBool,
    cleanup_pending: AtomicBool,
}

struct Worker {
    flags: Arc<Flags>,
    sender: SyncSender<Query>,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct State {
    enabled: bool,
    worker: Option<Worker>,
}

#[derive(Default, Clone)]
pub(super) struct Panel(Arc<Mutex<State>>);

impl Panel {
    pub(super) fn in_use(&self) -> bool {
        let state = self.0.lock().unwrap();
        state.enabled
            || state
                .worker
                .as_ref()
                .is_some_and(|worker| !worker.task.is_finished())
    }

    pub(super) fn connected(&self) -> bool {
        self.snapshot().1
    }

    fn snapshot(&self) -> (bool, bool, bool) {
        let state = self.0.lock().unwrap();
        let Some(worker) = state
            .worker
            .as_ref()
            .filter(|worker| !worker.task.is_finished())
        else {
            return (state.enabled, false, false);
        };
        (
            state.enabled,
            worker.flags.connected.load(Ordering::Acquire),
            worker.flags.cleanup_pending.load(Ordering::Acquire),
        )
    }

    pub(super) fn project(&self, mut inventory: Value) -> Value {
        let (enabled, connected, pending) = self.snapshot();
        if let Some(row) = inventory["clients"].as_array_mut().and_then(|rows| {
            rows.iter_mut()
                .find(|row| row["id"] == "claude" && row["installed"] == true)
        }) {
            row["localDesktop"] = json!(true);
            row["selectable"] = json!(true);
            row["enabled"] = json!(enabled);
            row["connected"] = json!(connected);
            row["canQuitDesktop"] = json!(false);
            row["readOnly"] = json!(true);
            row["setupStatus"] = json!(if connected {
                "connected"
            } else {
                "needs-initialization"
            });
            row["connectionState"] = row["setupStatus"].clone();
            row["reason"] = json!(if pending {
                "请在 Claude 中手动关闭开发者工具"
            } else if connected {
                "桌面连接可用"
            } else {
                "在本机初始化后查看 Code 和 Cowork 会话"
            });
            row["description"] = row["reason"].clone();
        }
        inventory
    }

    pub(super) fn status(&self, mut status: Value, directory: &Directory) -> Value {
        let (enabled, connected, pending) = self.snapshot();
        if enabled && let Ok(root) = plain_path(directory.root()) {
            status["claudeWorkspace"] = json!(root.join("claude-desktop"));
            status["backends"]["claude"] =
                json!({"connected":connected,"consoleCleanupPending":pending});
        }
        status
    }

    pub(super) async fn shutdown(&self) {
        let worker = {
            let mut state = self.0.lock().unwrap();
            state.enabled = false;
            state.worker.take()
        };
        if let Some(worker) = worker {
            worker.flags.cancelled.store(true, Ordering::Release);
            let _ = worker.task.await;
        }
    }

    async fn connect(&self, profiles: ClientProfiles) -> Result<()> {
        let (ready, reply) = oneshot::channel();
        {
            let mut state = self.0.lock().unwrap();
            ensure!(state.enabled, OFFLINE);
            ensure!(
                state
                    .worker
                    .as_ref()
                    .is_none_or(|worker| worker.task.is_finished()),
                "Claude 连接已存在或正在初始化"
            );
            let (sender, receiver) = mpsc::sync_channel(4);
            let flags = Arc::new(Flags::default());
            let worker = flags.clone();
            let task = spawn_blocking(move || {
                match initialize(profiles, &worker) {
                    Ok((target, slot)) => {
                        worker.connected.store(true, Ordering::Release);
                        if ready.send(Ok(())).is_ok() {
                            serve(|| target.verify(), slot, receiver, &worker);
                        }
                    }
                    Err(reason) => {
                        let _ = ready.send(Err(reason));
                    }
                }
                worker.connected.store(false, Ordering::Release);
            });
            state.worker = Some(Worker {
                sender,
                flags,
                task,
            });
        }
        reply.await.context(OFFLINE)?
    }

    pub(super) async fn read(&self, request: Read) -> Result<Value> {
        self.query(Request::Read(request)).await
    }

    async fn query(&self, request: Request) -> Result<Value> {
        let writing = matches!(&request,Request::Control {command,..} if command.writes());
        let (response, result) = oneshot::channel();
        {
            let state = self.0.lock().unwrap();
            let worker = state.worker.as_ref().context(OFFLINE)?;
            ensure!(
                state.enabled && worker.flags.connected.load(Ordering::Acquire),
                OFFLINE
            );
            worker
                .sender
                .try_send(Query { request, response })
                .map_err(|_| anyhow::anyhow!(BUSY))?;
        }
        if writing {
            return result
                .await
                .context("Claude Desktop 已断开，请核对原会话中的操作结果")?;
        }
        tokio::time::timeout(Duration::from_secs(90), result)
            .await
            .context(BUSY)?
            .context(OFFLINE)?
    }
}

fn initialize(profiles: ClientProfiles, flags: &Arc<Flags>) -> Result<(Target, mailbox::Mailbox)> {
    let target = Target::capture(profiles)?;
    let directory = &target.profiles.directory;
    let helper = bootstrap::Helper::new(directory.root())?;
    let (mut slot, source) = mailbox::Mailbox::prepare(
        workspace(directory)?,
        Path::new(&target.profile.canonical_path),
        flags.clone(),
    )?;
    slot.account_kind = target.binding.as_ref().map(|(kind, _)| *kind);
    helper.submit(&target, &source, &flags.cancelled)?;
    drop(source);
    slot.handshake()?;
    target.verify()?;
    if helper.cleanup(&target, &flags.cancelled).is_err() {
        flags.cleanup_pending.store(true, Ordering::Release);
    }
    target.verify()?;
    slot.poll()?;
    Ok((target, slot))
}

fn serve(
    verify: impl Fn() -> Result<()>,
    mut slot: mailbox::Mailbox,
    receiver: Receiver<Query>,
    flags: &Flags,
) {
    let mut library = Library::default();
    let mut last_check = Instant::now();
    while !flags.cancelled.load(Ordering::Acquire) && slot.poll().is_ok() {
        if last_check.elapsed() >= Duration::from_secs(5) {
            if verify().is_err() {
                break;
            }
            last_check = Instant::now();
        }
        match receiver.recv_timeout(Duration::from_millis(300)) {
            Ok(query) => {
                if query.response.is_closed() {
                    continue;
                }
                if verify().is_err() {
                    break;
                }
                let result = match query.request {
                    Request::Read(read) => library.read(&mut slot, read),
                    Request::Control {
                        command,
                        receipts,
                        _gate,
                    } => control::execute(&mut library, &mut slot, &receipts, command, &verify),
                };
                if verify().is_err() || flags.cancelled.load(Ordering::Acquire) {
                    break;
                }
                let _ = query.response.send(result);
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    flags.connected.store(false, Ordering::Release);
}

pub(super) fn handles(value: &Value) -> bool {
    matches!(
        value["action"].as_str(),
        Some("claude-prerequisites" | "connect-claude")
    ) || value["action"] == "toggle-client" && value["provider"] == "claude"
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    ToggleClient {
        provider: String,
        enabled: bool,
        #[serde(default)]
        quit_desktop: bool,
    },
    ClaudePrerequisites {
        #[serde(default)]
        request_permission: bool,
    },
    ConnectClaude {},
}

impl Console {
    pub(super) async fn claude_desktop_control(&self, action: &str, value: Value) -> Result<Value> {
        let command = Control::parse(action, value)?;
        let gate = if command.writes() {
            let gate = self.acquire_write_gate().await;
            ensure!(
                self.native_accounts.pending()?.is_none(),
                "请先核对上次接入切换"
            );
            Some(gate)
        } else {
            None
        };
        self.claude_desktop
            .query(Request::Control {
                command,
                receipts: self.receipts.clone(),
                _gate: gate,
            })
            .await
    }

    pub(super) async fn claude_desktop_action(&self, value: Value) -> Result<Value> {
        let command = serde_json::from_value(value).context("Claude Desktop 操作无效")?;
        let _write = self.acquire_write_gate().await;
        let panel = &self.claude_desktop;
        let profiles = self.local_profiles();
        match command {
            Action::ToggleClient {
                provider,
                enabled,
                quit_desktop,
            } => {
                ensure!(
                    provider == "claude" && !quit_desktop,
                    "请使用独立的 Claude 退出确认"
                );
                if enabled {
                    spawn_blocking(move || -> Result<()> {
                        native::installed_images(&profiles, bridge_storage::ClientFamily::Claude)?;
                        workspace(&profiles.directory)?;
                        Ok(())
                    })
                    .await??;
                    panel.0.lock().unwrap().enabled = true;
                } else {
                    panel.shutdown().await;
                }
            }
            Action::ClaudePrerequisites { request_permission } => {
                let (enabled, connected, _) = panel.snapshot();
                ensure!(enabled && !request_permission, OFFLINE);
                return spawn_blocking(move || {
                    let developer=developer_profile(&profiles)?.is_some();
                    Ok(json!({"installed":true,"supported":true,"platform":"win32","localDesktop":true,
                        "gatewayRunning":false,"connected":connected,"developerMode":developer,
                        "workspace":workspace(&profiles.directory)?,"accessibility":{"setupState":"not-required"}}))
                }).await?;
            }
            Action::ConnectClaude {} => {
                if self.native_accounts.pending()?.is_some() {
                    bail!("请先核对上次接入切换");
                }
                panel.connect(profiles).await?;
            }
        }
        self.client_inventory().await
    }
}
