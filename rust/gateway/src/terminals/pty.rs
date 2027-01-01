//! A PTY belongs to a login and thread, independently of its HTTP/WS readers.
use super::{JobKey, MAX_ACTIVE, MAX_ACTIVE_PER_OWNER, MAX_RECORDED};
use crate::{auth::RequestClient, server::Gateway, workspace::local_access};
use anyhow::{Context, Result, ensure};
use bridge_domain::{CanonicalPath, PathFlavor, ThreadProvenance};
use bridge_platform::terminal::{Login, Master, Shell};
use bridge_providers::terminals::{InputReceipts, Output, complete_path, validate_dimensions};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, Semaphore},
    task::spawn_blocking,
    time::timeout,
};
use uuid::Uuid;

const IDLE: Duration = Duration::from_secs(3600);
const CLOSED: &str = "终端已关闭，请重新打开";

#[async_trait::async_trait]
pub(crate) trait SocketSession: Send + Sync {
    fn authorized(&self) -> bool;
    async fn read(&self, after: u64, wait_ms: u64, chunked: bool) -> Value;
    async fn execute(self: Arc<Self>, action: Operation) -> Result<Value>;
}

#[async_trait::async_trait]
impl SocketSession for Session {
    fn authorized(&self) -> bool {
        Session::authorized(self)
    }
    async fn read(&self, after: u64, wait_ms: u64, chunked: bool) -> Value {
        Session::read(self, after, wait_ms, chunked).await
    }
    async fn execute(self: Arc<Self>, action: Operation) -> Result<Value> {
        Session::execute(&self, action).await
    }
}

#[derive(Default)]
struct Registry {
    // None is a tombstone. Never let an old open request start another shell.
    sessions: HashMap<JobKey, Option<Arc<Session>>>,
    shutdown: bool,
}

pub(crate) struct Sessions {
    registry: Mutex<Registry>,
    pub sockets: Arc<Semaphore>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            registry: Mutex::default(),
            sockets: Arc::new(Semaphore::new(32)),
        }
    }
}

pub(crate) struct Binding {
    gateway: Weak<Gateway>,
    client: RequestClient,
    key: JobKey,
    target: ThreadProvenance,
}

// A removed project cannot be canonicalized. Check the exact indexed identity
// here and resolve the directory only on info or first open. Other workspace
// operations still require a live, canonical directory via Codex::provenance.
pub(crate) async fn target(service: &Gateway, thread: Uuid) -> Result<ThreadProvenance> {
    ensure!(local_access(service));
    let mut rows = timeout(
        Duration::from_secs(5),
        service.codex.activity_sessions(vec![thread]),
    )
    .await??;
    let row = rows.pop().context("找不到终端会话")?;
    ensure!(rows.is_empty() && row.id == thread);
    let target = ThreadProvenance {
        thread_id: row.id,
        source: row.source,
        provider: row.model_provider,
        cwd: CanonicalPath::new(row.cwd, PathFlavor::Posix)?,
    };
    target.validate_for_attach()?;
    Ok(target)
}

impl Binding {
    pub fn new(
        gateway: &Arc<Gateway>,
        client: RequestClient,
        owner: String,
        target: ThreadProvenance,
        id: Uuid,
    ) -> Self {
        Self {
            gateway: Arc::downgrade(gateway),
            client,
            key: JobKey {
                owner,
                thread: target.thread_id,
                id,
            },
            target,
        }
    }

    fn current(&self) -> bool {
        self.gateway
            .upgrade()
            .is_some_and(|service| super::permitted(&service, self.client, &self.key.owner))
    }
}

impl Sessions {
    pub(super) fn revision(&self, key: &JobKey) -> Option<u64> {
        let session = self.registry.lock().unwrap().sessions.get(key)?.clone()?;
        if !session.authorized() {
            return None;
        }
        let state = session.state.lock().unwrap();
        Some(state.output.cursor().wrapping_mul(2) | u64::from(state.running))
    }

    pub fn get(&self, binding: &Binding) -> Option<Arc<Session>> {
        let registry = self.registry.lock().unwrap();
        registry
            .sessions
            .get(&binding.key)?
            .clone()
            .filter(|session| session.authorized() && session.binding.target == binding.target)
    }

    pub fn open(
        &self,
        binding: Binding,
        cols: u16,
        rows: u16,
        resolve: impl FnOnce() -> Result<(Login, PathBuf)>,
    ) -> Result<Arc<Session>> {
        validate_dimensions(cols, rows)?;
        let mut registry = self.registry.lock().unwrap();
        ensure!(
            !registry.shutdown && binding.current() && !binding.key.id.is_nil(),
            CLOSED
        );
        if let Some(previous) = registry.sessions.get(&binding.key) {
            return previous
                .clone()
                .filter(|session| session.binding.target == binding.target)
                .context(CLOSED);
        }
        let mut active = 0;
        let mut owned = 0;
        for (key, slot) in &mut registry.sessions {
            if let Some(session) = slot {
                if !session.state.lock().unwrap().running {
                    *slot = None;
                    continue;
                }
                active += 1;
                owned += usize::from(key.owner == binding.key.owner);
            }
        }
        ensure!(
            active < MAX_ACTIVE && owned < MAX_ACTIVE_PER_OWNER,
            "请先关闭其他终端"
        );
        ensure!(
            registry.sessions.len() < MAX_RECORDED,
            "终端记录已满，请重启网关"
        );
        let (login, cwd) = resolve()?;
        ensure!(binding.current(), CLOSED);
        let slot = registry.sessions.entry(binding.key.clone()).or_default();
        let (shell, master) = Shell::open(&login, &cwd, cols, rows)?;
        let master = Arc::new(master);
        let session = Arc::new(Session {
            binding,
            cwd,
            shell: login.shell,
            state: Mutex::new(State {
                running: true,
                output: Output::default(),
                exit_code: None,
                message: "",
                touched: Instant::now(),
            }),
            writer: Mutex::new(Some(Writer {
                master: master.clone(),
                receipts: InputReceipts::default(),
            })),
            closing: AtomicBool::new(false),
            changed: Notify::new(),
        });
        let worker = session.clone();
        std::thread::Builder::new()
            .name("bridge-pty".into())
            .spawn(move || worker.supervise(master, shell))?;
        *slot = Some(session.clone());
        Ok(session)
    }

    pub async fn stop_all(&self, shutdown: bool) {
        let sessions: Vec<_> = {
            let mut registry = self.registry.lock().unwrap();
            registry.shutdown |= shutdown;
            registry
                .sessions
                .values()
                .filter_map(Clone::clone)
                .collect()
        };
        for session in &sessions {
            session.closing.store(true, Ordering::Release);
        }
        for session in sessions {
            session.wait_closed().await;
            // Keep closing sessions visible to simultaneous shutdown waiters.
            // Once closed, only keep the idempotency tombstone across re-enable.
            if let Some(slot) = self
                .registry
                .lock()
                .unwrap()
                .sessions
                .get_mut(&session.binding.key)
            {
                *slot = None;
            }
        }
    }
}

struct Writer {
    master: Arc<Master>,
    receipts: InputReceipts,
}

struct State {
    output: Output,
    running: bool,
    exit_code: Option<i32>,
    message: &'static str,
    touched: Instant,
}

pub(crate) struct Session {
    binding: Binding,
    cwd: PathBuf,
    shell: PathBuf,
    state: Mutex<State>,
    writer: Mutex<Option<Writer>>,
    closing: AtomicBool,
    changed: Notify,
}

impl Session {
    pub fn authorized(&self) -> bool {
        self.binding.current()
    }

    fn supervise(&self, master: Arc<Master>, shell: Shell) {
        let mut buffer = [0u8; 32768];
        let reason = loop {
            if self.closing.load(Ordering::Acquire) || !self.authorized() {
                break "终端已关闭";
            }
            if self.state.lock().unwrap().touched.elapsed() >= IDLE {
                break "终端闲置 60 分钟，已关闭";
            }
            match master.read(&mut buffer) {
                Ok(Some(0)) => break "",
                Ok(Some(count)) => {
                    self.state.lock().unwrap().output.append(&buffer[..count]);
                    self.changed.notify_waiters();
                }
                Ok(None) if shell.exited().unwrap_or(true) => break "",
                Ok(None) => (),
                Err(_) => break "终端读取失败",
            }
        };
        self.closing.store(true, Ordering::Release);
        self.writer.lock().unwrap().take();
        let code = shell.finish().ok().flatten();
        drop(master);
        let mut state = self.state.lock().unwrap();
        state.output.finish();
        state.exit_code = code;
        state.message = reason;
        state.running = false;
        self.changed.notify_waiters();
    }

    pub async fn read(&self, after: u64, wait_ms: u64, chunked: bool) -> Value {
        let changed = self.changed.notified();
        let wait = {
            let state = self.state.lock().unwrap();
            wait_ms > 0 && state.running && state.output.cursor() == after
        };
        if wait {
            let _ = timeout(Duration::from_millis(wait_ms.min(1000)), changed).await;
        }
        let state = self.state.lock().unwrap();
        let mut value = if chunked {
            state.output.read_chunk(after, 16384)
        } else {
            state.output.read(after)
        };
        value["cwd"] = json!(self.cwd);
        value["shell"] = json!(self.shell);
        value["mode"] = json!("pty");
        value["host"] = json!("local");
        value["exitCode"] = json!(state.exit_code);
        value["message"] = json!(state.message);
        value["running"] = json!(state.running || value["cursor"] != state.output.cursor());
        value
    }

    pub async fn close(&self) {
        self.closing.store(true, Ordering::Release);
        self.wait_closed().await;
    }

    async fn wait_closed(&self) {
        loop {
            let changed = self.changed.notified();
            if !self.state.lock().unwrap().running {
                return;
            }
            changed.await;
        }
    }

    pub async fn execute(self: &Arc<Self>, action: Operation) -> Result<Value> {
        let gateway = self.binding.gateway.upgrade().context(CLOSED)?;
        ensure!(
            target(&gateway, self.binding.key.thread).await? == self.binding.target,
            CLOSED
        );
        let session = self.clone();
        spawn_blocking(move || {
            let mut guard = session.writer.lock().unwrap();
            let writer = guard.as_mut().context(CLOSED)?;
            ensure!(
                session.authorized() && !session.closing.load(Ordering::Acquire),
                CLOSED
            );
            match action {
                Operation::Input { input_id, data } => {
                    writer.receipts.write(input_id.as_u128(), &data, |bytes| {
                        session.state.lock().unwrap().touched = Instant::now();
                        writer.master.write(bytes)
                    })?;
                    Ok(json!({"accepted":true}))
                }
                Operation::Resize { cols, rows } => {
                    validate_dimensions(cols, rows)?;
                    writer.master.resize(cols, rows)?;
                    Ok(json!({"resized":true}))
                }
                Operation::Complete {
                    text,
                    selection_start,
                } => {
                    let cwd = writer.master.foreground_directory()?;
                    ensure!(
                        cwd.starts_with(session.cwd.canonicalize()?),
                        "补全目录超出终端初始目录"
                    );
                    let result = complete_path(&cwd, &text, selection_start)?;
                    ensure!(
                        writer.master.foreground_directory()? == cwd,
                        "终端目录已变化"
                    );
                    Ok(result)
                }
            }
        })
        .await?
    }
}

pub(crate) enum Operation {
    Input {
        input_id: Uuid,
        data: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Complete {
        text: String,
        selection_start: usize,
    },
}
