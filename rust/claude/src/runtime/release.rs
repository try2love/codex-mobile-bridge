//! A normal release closes only the selected, idle Claude stream. It must
//! never run the host-shutdown path that can abort a slow child.
use super::{
    ClaudeCliRuntime, ClaudeRuntimeStatus as State, RuntimeCommand, SessionIdentity, lock_status,
};
use crate::ClaudeCliStore;
use anyhow::{Context, Result, ensure};
use bridge_domain::cli_release::{
    Item, Mode, Provider, Request, Reservation, Scope, Status, Target,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncRead,
    process::Child,
    sync::{Mutex as Gate, mpsc, oneshot, watch},
    time::{sleep, timeout},
};
use uuid::Uuid;

const CONFIRM: Duration = Duration::from_secs(20);
type Authorized = Arc<dyn Fn() -> bool + Send + Sync>;
type Transition = Arc<dyn Fn(Item, Status) -> Result<bool> + Send + Sync>;

// The panel sends opaque keys. A mixed or foreign selection must fail before
// reserving any part of it, even when the native session UUIDs are identical.
#[derive(Deserialize)]
#[serde(try_from = "Selection")]
pub struct ClaudeReleaseRequest(pub Request);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    id: Uuid,
    mode: Mode,
    connections: Vec<String>,
}

impl TryFrom<Selection> for ClaudeReleaseRequest {
    type Error = anyhow::Error;

    fn try_from(selection: Selection) -> Result<Self> {
        let mut keys = Vec::new();
        for key in selection.connections {
            let value = key
                .strip_prefix("claude:")
                .context("请选择本机 Claude Code 连接")?;
            let id = Uuid::parse_str(value)?;
            ensure!(id.to_string() == value, "Claude Code 连接标识无效");
            keys.push(id);
        }
        Ok(Self(Request {
            id: selection.id,
            mode: selection.mode,
            connections: keys,
        }))
    }
}

#[derive(Clone)]
pub(super) struct Guard {
    key: Uuid,
    authorized: Authorized,
}

impl Guard {
    pub(super) fn valid(&self, selection: &watch::Sender<Uuid>) -> bool {
        (self.authorized)() && *selection.borrow() == self.key
    }
}

struct Connection {
    target: Target,
    generation: Uuid,
    selection: watch::Receiver<Uuid>,
    state: Arc<Mutex<State>>,
    commands: mpsc::Sender<RuntimeCommand>,
}

pub struct ClaudeConnections {
    scope: Scope,
    store: ClaudeCliStore,
    gate: Arc<Gate<()>>,
    authorized: Authorized,
    connections: HashMap<Uuid, Connection>,
}

impl ClaudeConnections {
    pub fn new(
        store: ClaudeCliStore,
        login: Option<&str>,
        instance: Uuid,
        gate: Arc<Gate<()>>,
        authorized: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        let profile = Sha256::new()
            .chain_update(b"claude-local-release\0")
            .chain_update(login.unwrap_or_default())
            .chain_update([0])
            .chain_update(store.profile_dir().as_os_str().as_encoded_bytes())
            .finalize()
            .into();
        Self {
            scope: Scope {
                profile,
                instance,
                provider: Provider::Claude,
            },
            store,
            gate,
            authorized: Arc::new(authorized),
            connections: HashMap::new(),
        }
    }

    pub fn add(&mut self, runtime: &ClaudeCliRuntime) {
        if matches!(
            runtime.status(),
            State::Failed | State::Exited | State::Closing
        ) {
            return;
        }
        let key = *runtime.release_key.borrow();
        let target = Target {
            key,
            thread: runtime.session_id,
            binding: Sha256::digest(runtime.profile_identity.as_bytes()).into(),
        };
        self.connections.insert(
            key,
            Connection {
                target,
                generation: runtime.owner_generation,
                selection: runtime.release_key.clone(),
                state: runtime.state.clone(),
                commands: runtime.commands.clone(),
            },
        );
    }

    pub fn scope(&self) -> Result<Scope> {
        ensure!((self.authorized)(), "Claude Code 连接管理不可用");
        Ok(self.scope)
    }

    pub fn targets(&self) -> Vec<Target> {
        self.connections
            .values()
            .map(|entry| entry.target)
            .collect()
    }

    pub fn snapshot(&self, history: &[Item]) -> Result<Value> {
        self.scope()?;
        let connections: Vec<_> = self
            .connections
            .values()
            .map(|entry| row(entry.target))
            .collect();
        let operations: Vec<_> = history
            .chunk_by(|a, b| a.request == b.request)
            .map(operation)
            .collect();
        Ok(json!({"connections":connections, "operations":operations}))
    }

    pub fn submit(
        self,
        reservation: Reservation,
        transition: impl Fn(Item, Status) -> Result<bool> + Send + Sync + 'static,
    ) -> Value {
        let items = match reservation {
            Reservation::Existing(items) => return operation(&items),
            Reservation::New(items) => items,
        };
        let manager = Arc::new(self);
        let writer: Transition = Arc::new(transition);
        for &item in &items {
            let manager = manager.clone();
            let writer = writer.clone();
            tokio::spawn(async move { manager.run(item, writer).await });
        }
        operation(&items)
    }

    async fn run(&self, mut item: Item, writer: Transition) {
        let result = if let Some((_, previous)) = item.observes {
            let store = self.store.clone();
            if !(self.authorized)() {
                return finish(writer, item, Status::Failed).await;
            }
            tokio::task::spawn_blocking(move || {
                // Registry absence alone cannot establish that an unknown
                // process exited. Detached already carries the child wait.
                if previous == Status::Detached && unregistered(&store, item.target) {
                    Status::Released
                } else {
                    previous
                }
            })
            .await
            .unwrap_or(Status::Unknown)
        } else {
            loop {
                match self.attempt(&mut item, &writer).await {
                    Ok(Some(status)) => break status,
                    Ok(None) => sleep(Duration::from_secs(1)).await,
                    Err(_) if item.status == Status::Releasing => break Status::Unknown,
                    Err(_) => break Status::Failed,
                }
            }
        };
        finish(writer, item, result).await;
    }

    async fn attempt(&self, item: &mut Item, writer: &Transition) -> Result<Option<Status>> {
        let dispatch = self.gate.clone().lock_owned().await;
        let connection = self
            .connections
            .get(&item.target.key)
            .context("原 Claude 连接已关闭")?;
        ensure!(
            connection.target == item.target
                && *connection.selection.borrow() == item.target.key
                && !connection.commands.is_closed()
                && (self.authorized)(),
            "Claude 连接或任务已变化"
        );
        let state = *lock_status(&connection.state);
        let active = matches!(state, State::Running | State::ApprovalRequired);
        if (active && item.mode == Mode::Wait)
            || matches!(state, State::Interrupted | State::Interrupting)
        {
            return Ok(None);
        }
        ensure!(active || state == State::Idle, "Claude 状态不可用");
        let update = writer.clone();
        let current = *item;
        if !tokio::task::spawn_blocking(move || update(current, Status::Releasing)).await?? {
            return Ok(Some(Status::Superseded));
        }
        item.status = Status::Releasing;
        let guard = Guard {
            key: item.target.key,
            authorized: self.authorized.clone(),
        };
        if active {
            let (response, result) = oneshot::channel();
            connection
                .commands
                .send(RuntimeCommand::Interrupt {
                    owner_generation: connection.generation,
                    operation_uuid: item.request,
                    release: Some(guard.clone()),
                    response,
                })
                .await?;
            result.await?.map_err(anyhow::Error::msg)?;
            timeout(CONFIRM, async {
                while *lock_status(&connection.state) == State::Interrupted {
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await?;
            ensure!(
                *lock_status(&connection.state) == State::Idle,
                "Claude 中断结果待核对"
            );
        }
        let (response, mut result) = oneshot::channel();
        connection
            .commands
            .send(RuntimeCommand::Release {
                guard,
                // Serialize through the final owner check and actual EOF, then
                // let other sessions run while the child flushes and exits.
                dispatch,
                interrupted: active,
                response,
            })
            .await?;
        if let Ok(status) = timeout(CONFIRM, &mut result).await {
            let status = status?;
            return Ok(Some(if active && status == Status::Failed {
                Status::Unknown
            } else {
                status
            }));
        }
        let update = writer.clone();
        let current = *item;
        ensure!(tokio::task::spawn_blocking(move || update(current, Status::Unknown)).await??);
        item.status = Status::Unknown;
        Ok(Some(result.await.unwrap_or(Status::Unknown)))
    }
}

async fn finish(writer: Transition, item: Item, status: Status) {
    let _ = tokio::task::spawn_blocking(move || writer(item, status)).await;
}

fn unregistered(store: &ClaudeCliStore, target: Target) -> bool {
    store
        .profile_identity()
        .is_ok_and(|id| <[u8; 32]>::from(Sha256::digest(id.as_bytes())) == target.binding)
        && store.verify_session_registry(target.thread, None).is_ok()
}

pub(super) async fn wait_for_exit(
    child: &mut Child,
    mut output: impl AsyncRead + Unpin,
    identity: &SessionIdentity,
    interrupted: bool,
) -> Status {
    // Native print mode may finish with code 1 after a confirmed interrupt.
    let mut sink = tokio::io::sink();
    let result = tokio::select! {
        result = child.wait() => result,
        _ = tokio::io::copy(&mut output, &mut sink) => child.wait().await,
    };
    if !result.is_ok_and(|exit| exit.success() || (interrupted && exit.code() == Some(1))) {
        return Status::Unknown;
    }
    let owner = identity.owner.clone();
    let session = identity.session;
    let cleared = tokio::task::spawn_blocking(move || {
        owner
            .store
            .profile_identity()
            .is_ok_and(|id| id == owner.profile_identity)
            && owner.store.verify_session_registry(session, None).is_ok()
    })
    .await
    .unwrap_or(false);
    if cleared {
        Status::Released
    } else {
        Status::Detached
    }
}

fn row(target: Target) -> Value {
    json!({"key":format!("claude:{}", target.key), "sessionId":format!("claude:local:{}", target.thread),
        "provider":"claude", "host":"local"})
}

fn operation(items: &[Item]) -> Value {
    let results: Vec<_> = items
        .iter()
        .map(|item| {
            let mut result = row(item.target);
            result["status"] = json!(item.status);
            if let Some((id, _)) = item.observes {
                result["operationId"] = json!(id);
            }
            result
        })
        .collect();
    json!({"id":items[0].request,"mode":items[0].mode,"results":results})
}
