//! Login-owned SSH terminal handles. Browser disconnect is not shell exit.
use super::{
    MAX_ACTIVE, MAX_ACTIVE_PER_OWNER, MAX_RECORDED,
    pty::{Operation, SocketSession},
};
use crate::{auth::RequestClient, server::Gateway};
use anyhow::{Context, Result, ensure};
use bridge_app::RemoteTerminal;
use bridge_domain::terminal::{Action, Directory, Info, Reply, State as RemoteState};
use bridge_providers::terminals::Output;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex as SyncMutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, Notify, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) struct Key {
    pub owner: String,
    pub host: String,
    pub thread: Uuid,
    pub id: Uuid,
}
#[derive(Clone, PartialEq)]
enum Mode {
    Pty(u16, u16),
    Command([u8; 32]),
}
enum Launch {
    Pty(u16, u16),
    Command(String),
}
impl Launch {
    fn mode(&self) -> Mode {
        match self {
            Self::Pty(cols, rows) => Mode::Pty(*cols, *rows),
            Self::Command(command) => Mode::Command(Sha256::digest(command.as_bytes()).into()),
        }
    }
}
#[derive(Default)]
struct Registry {
    entries: HashMap<Key, Option<Arc<Session>>>,
    pending: HashSet<Key>,
    cancel: CancellationToken,
    shutdown: bool,
}
pub(crate) struct Sessions {
    registry: Arc<SyncMutex<Registry>>,
    slots: Arc<Semaphore>,
}
impl Default for Sessions {
    fn default() -> Self {
        Self {
            registry: Arc::default(),
            slots: Arc::new(Semaphore::new(MAX_ACTIVE)),
        }
    }
}
struct Reservation {
    registry: Arc<SyncMutex<Registry>>,
    key: Key,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.registry.lock().unwrap().pending.remove(&self.key);
    }
}

pub(crate) async fn alias(service: &Gateway, host: &str) -> Result<String> {
    ensure!(crate::workspace::local_access(service), "没有终端管理权限");
    ensure!(
        !host.is_empty() && host != "local" && !host.starts_with("wsl:"),
        "无效 SSH 主机"
    );
    service
        .codex
        .remote_hosts()
        .await?
        .into_iter()
        .find(|row| row.host_id == host)
        .map(|row| row.alias)
        .context("未知 SSH 主机")
}

impl Sessions {
    pub async fn revision(&self, key: &Key, pty: bool) -> Option<u64> {
        let session = self.get(key).await?;
        if session.is_command() == pty {
            return None;
        }
        let state = session.state.lock().unwrap();
        Some(state.output.cursor().wrapping_mul(2) | u64::from(state.running))
    }
    pub async fn get(&self, key: &Key) -> Option<Arc<Session>> {
        let session = self.registry.lock().unwrap().entries.get(key)?.clone()?;
        if session.current().await {
            Some(session)
        } else {
            None
        }
    }
    pub async fn open(
        &self,
        service: &Arc<Gateway>,
        client: RequestClient,
        key: Key,
        directory: Directory,
        cols: u16,
        rows: u16,
    ) -> Result<Arc<Session>> {
        bridge_providers::terminals::validate_dimensions(cols, rows)?;
        self.open_inner(service, client, key, directory, Launch::Pty(cols, rows))
            .await
    }
    pub async fn command(
        &self,
        service: &Arc<Gateway>,
        client: RequestClient,
        key: Key,
        directory: Directory,
        command: String,
    ) -> Result<Arc<Session>> {
        ensure!(
            bridge_domain::terminal::valid_command(&command),
            "请输入有效命令"
        );
        self.open_inner(service, client, key, directory, Launch::Command(command))
            .await
    }
    async fn open_inner(
        &self,
        service: &Arc<Gateway>,
        client: RequestClient,
        key: Key,
        directory: Directory,
        launch: Launch,
    ) -> Result<Arc<Session>> {
        let mode = launch.mode();
        ensure!(
            !key.id.is_nil() && super::permitted(service, client, &key.owner),
            "没有终端管理权限"
        );
        let registered = alias(service, &key.host).await?;
        let (permit, generation) = {
            let mut r = self.registry.lock().unwrap();
            ensure!(!r.shutdown, "网关正在关闭");
            if let Some(entry) = r.entries.get(&key) {
                let s = entry.as_ref().context("上次终端打开结果未确认，不会重试")?;
                ensure!(
                    s.directory == directory && s.mode == mode && s.alias == registered,
                    "终端打开参数已变化"
                );
                ensure!(s.authorized(), "终端授权已失效");
                return Ok(s.clone());
            }
            ensure!(r.entries.len() < MAX_RECORDED, "终端记录已满");
            ensure!(
                r.entries
                    .keys()
                    .filter(|k| k.owner == key.owner)
                    .filter(|k| r
                        .entries
                        .get(*k)
                        .is_some_and(|s| s.as_ref().is_some_and(|s| !s.closed.is_cancelled())
                            || r.pending.contains(*k)))
                    .count()
                    < MAX_ACTIVE_PER_OWNER,
                "当前登录的终端数量已达上限"
            );
            let permit = self
                .slots
                .clone()
                .try_acquire_owned()
                .context("终端数量已达上限")?;
            r.entries.insert(key.clone(), None);
            r.pending.insert(key.clone());
            (permit, r.cancel.clone())
        };
        let _reservation = Reservation {
            registry: self.registry.clone(),
            key: key.clone(),
        };
        let factory = service
            .remote_library_factory
            .as_ref()
            .context("当前安装包缺少 Rust SSH 助手")?;
        let opening = async {
            let mut channel = factory.terminal(&registered, key.thread).await?;
            let result = async {
                let Reply::Info(info) = channel.request(Action::Inspect { directory }).await?
                else {
                    anyhow::bail!("SSH 终端目录不可用")
                };
                ensure!(
                    info.target.thread_id == key.thread
                        && info.target.validate_for_attach().is_ok()
                );
                ensure!(
                    super::permitted(service, client, &key.owner)
                        && alias(service, &key.host).await? == registered
                );
                let action = match launch {
                    Launch::Pty(cols, rows) => Action::Open {
                        expected: info.target.clone(),
                        directory,
                        cols,
                        rows,
                    },
                    Launch::Command(command) => Action::StartCommand {
                        id: key.id,
                        expected: info.target.clone(),
                        directory,
                        command,
                    },
                };
                let Reply::State(initial) = channel.request(action).await? else {
                    anyhow::bail!("SSH 终端打开结果未确认")
                };
                ensure!(initial.cwd == info.cwd && initial.shell == info.shell);
                Ok::<_, anyhow::Error>((info, initial))
            }
            .await;
            let (info, initial) = match result {
                Ok(v) => v,
                Err(e) => {
                    let _ = channel.close().await;
                    return Err(e);
                }
            };
            Ok::<_, anyhow::Error>((channel, info, initial))
        };
        let (channel, info, initial) = tokio::select! {
            result=opening=>result?,
            _=generation.cancelled()=>anyhow::bail!("终端入口已关闭"),
        };
        let session = Arc::new(Session {
            gateway: Arc::downgrade(service),
            client,
            key: key.clone(),
            alias: registered,
            info,
            directory,
            mode,
            channel: Mutex::new(Some(channel)),
            state: SyncMutex::new(State {
                output: Output::default(),
                running: true,
                exit_code: None,
                message: String::new(),
            }),
            cancel: generation.child_token(),
            closed: CancellationToken::new(),
            changed: Notify::new(),
            revoked: AtomicBool::new(false),
        });
        session.apply(initial)?;
        {
            let mut r = self.registry.lock().unwrap();
            if r.shutdown || !session.authorized() {
                session.cancel.cancel();
            }
            r.entries.insert(key, Some(session.clone()));
        }
        let worker = session.clone();
        tokio::spawn(async move {
            worker.supervise(permit).await;
        });
        Ok(session)
    }
    pub async fn stop_all(&self, shutdown: bool) {
        let rows = {
            let mut r = self.registry.lock().unwrap();
            r.shutdown |= shutdown;
            r.cancel.cancel();
            r.cancel = CancellationToken::new();
            r.entries
                .values()
                .filter_map(Clone::clone)
                .collect::<Vec<_>>()
        };
        for s in &rows {
            s.cancel.cancel();
        }
        for s in rows {
            s.closed.cancelled().await;
        }
        // Opening requests hold the same permits. Cancellation must release
        // those pipes as well before service shutdown is acknowledged.
        let _ = self
            .slots
            .clone()
            .acquire_many_owned(MAX_ACTIVE as u32)
            .await;
    }
}
struct State {
    output: Output,
    running: bool,
    exit_code: Option<i32>,
    message: String,
}
pub(crate) struct Session {
    gateway: Weak<Gateway>,
    client: RequestClient,
    key: Key,
    alias: String,
    info: Info,
    directory: Directory,
    mode: Mode,
    channel: Mutex<Option<Box<dyn RemoteTerminal>>>,
    state: SyncMutex<State>,
    cancel: CancellationToken,
    closed: CancellationToken,
    changed: Notify,
    revoked: AtomicBool,
}
impl Session {
    pub fn is_command(&self) -> bool {
        matches!(self.mode, Mode::Command(_))
    }
    pub fn directory(&self) -> Directory {
        self.directory
    }
    async fn current(&self) -> bool {
        let Some(g) = self.gateway.upgrade() else {
            return false;
        };
        let current = self.authorized()
            && alias(&g, &self.key.host)
                .await
                .is_ok_and(|alias| alias == self.alias);
        if !current {
            self.revoked.store(true, Ordering::Release);
            self.cancel.cancel();
        }
        current
    }
    fn apply(&self, next: RemoteState) -> Result<()> {
        ensure!(
            next.cwd == self.info.cwd
                && next.shell == self.info.shell
                && next.output.len() <= 512 * 1024
                && next.cursor <= 1_000_000_000_000,
            "无效 SSH 终端输出"
        );
        let mut state = self.state.lock().unwrap();
        if next.reset {
            state.output.reset(&next.output, next.cursor)?;
        } else {
            ensure!(
                state.output.cursor() + next.output.chars().count() as u64 == next.cursor,
                "SSH 终端输出不连续"
            );
            state.output.append(next.output.as_bytes());
        }
        state.running = next.running;
        state.exit_code = next.exit_code;
        state.message = next.message;
        self.changed.notify_waiters();
        Ok(())
    }
    async fn supervise(self: Arc<Self>, _permit: OwnedSemaphorePermit) {
        let result = async {
            loop {
                ensure!(self.current().await, "终端授权已失效");
                {
                    let mut c = self.channel.lock().await;
                    let after = {
                        let s = self.state.lock().unwrap();
                        if !s.running {
                            break;
                        }
                        s.output.cursor()
                    };
                    let reply = c
                        .as_mut()
                        .context("SSH 终端已断开")?
                        .request(Action::Read {
                            after,
                            wait_ms: 500,
                        })
                        .await?;
                    let Reply::State(state) = reply else {
                        anyhow::bail!("无效 SSH 终端回执")
                    };
                    self.apply(state)?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        let message = tokio::select! {result=result=>result.err().map(|_|"SSH 终端连接已中断，请核对执行结果；不会自动重连或重放"),_ = self.cancel.cancelled()=>Some("终端已关闭")};
        if let Some(mut channel) = self.channel.lock().await.take() {
            let _ = channel.close().await;
        }
        let mut state = self.state.lock().unwrap();
        state.running = false;
        if let Some(message) = message {
            state.message = message.into();
        }
        drop(state);
        self.closed.cancel();
        self.changed.notify_waiters();
    }
    pub async fn close(&self) {
        self.cancel.cancel();
        self.closed.cancelled().await;
    }
    pub async fn stop_command(&self, after: u64) -> Result<Value> {
        ensure!(self.is_command() && self.current().await, "命令终端不可用");
        let mut channel = self.channel.lock().await;
        ensure!(
            self.current().await && !self.cancel.is_cancelled(),
            "终端授权已失效"
        );
        let cursor = {
            let state = self.state.lock().unwrap();
            if state.running {
                Some(state.output.cursor())
            } else {
                None
            }
        };
        if let Some(after) = cursor {
            let reply = channel
                .as_mut()
                .context("SSH 终端已断开")?
                .request(Action::StopCommand { after })
                .await;
            let result = match reply {
                Ok(Reply::State(state)) if !state.running => self.apply(state),
                _ => Err(anyhow::anyhow!("命令停止结果未确认，不会自动重放")),
            };
            if let Err(error) = result {
                self.cancel.cancel();
                return Err(error);
            }
        }
        drop(channel);
        Ok(self.read(after, 0, false).await)
    }
}

#[async_trait::async_trait]
impl SocketSession for Session {
    fn authorized(&self) -> bool {
        !self.revoked.load(Ordering::Acquire)
            && self
                .gateway
                .upgrade()
                .is_some_and(|g| super::permitted(&g, self.client, &self.key.owner))
    }
    async fn read(&self, after: u64, wait_ms: u64, chunked: bool) -> Value {
        let changed = self.changed.notified();
        let wait = {
            let s = self.state.lock().unwrap();
            s.running && s.output.cursor() == after
        };
        if wait && wait_ms > 0 {
            let _ = tokio::time::timeout(Duration::from_millis(wait_ms.min(1000)), changed).await;
        }
        self.current().await;
        let s = self.state.lock().unwrap();
        let mut v = if chunked {
            s.output.read_chunk(after, 16384)
        } else {
            s.output.read(after)
        };
        v["cwd"] = json!(self.info.cwd);
        v["shell"] = json!(self.info.shell);
        v["host"] = json!(self.key.host);
        v["mode"] = json!(if self.is_command() { "command" } else { "pty" });
        v["running"] = json!(s.running || v["cursor"] != s.output.cursor());
        v["exitCode"] = json!(s.exit_code);
        v["message"] = json!(s.message);
        v
    }
    async fn execute(self: Arc<Self>, operation: Operation) -> Result<Value> {
        ensure!(!self.is_command(), "命令终端不接受交互输入");
        ensure!(
            self.current().await && !self.closed.is_cancelled() && !self.cancel.is_cancelled(),
            "终端已关闭"
        );
        let action = match operation {
            Operation::Input { input_id, data } => Action::Input { input_id, data },
            Operation::Resize { cols, rows } => Action::Resize { cols, rows },
            Operation::Complete {
                text,
                selection_start,
            } => Action::Complete {
                text,
                selection_start,
            },
        };
        let mut channel = self.channel.lock().await;
        // A read may hold the pipe while logout or host changes revoke access.
        // Recheck after obtaining it, immediately before sending any input.
        ensure!(
            self.current().await && !self.closed.is_cancelled() && !self.cancel.is_cancelled(),
            "终端已关闭"
        );
        let result = channel
            .as_mut()
            .context("SSH 终端已断开")?
            .request(action)
            .await;
        match result {
            Ok(Reply::Accepted) => Ok(json!({"accepted":true})),
            Ok(Reply::Resized) => Ok(json!({"resized":true})),
            Ok(Reply::Completion(value)) => Ok(serde_json::to_value(value)?),
            _ => {
                self.cancel.cancel();
                anyhow::bail!("终端操作未确认，请核对执行结果，不会自动重放")
            }
        }
    }
}
