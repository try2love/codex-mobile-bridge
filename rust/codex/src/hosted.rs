//! One App-owned native stdio connection. This module opens no listener and
//! grants no process identity; endpoint admission belongs to the host adapter.
mod arguments;
#[cfg(any(windows, unix, test))]
pub(crate) mod client;
#[cfg(any(windows, unix, test))]
pub(crate) mod control;
mod router;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod unix;
#[cfg(windows)]
pub mod windows;

use crate::app_server::AppServerError;
use router::{Action, Router};
use serde_json::Value;
use std::{collections::HashMap, io, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{broadcast, mpsc, oneshot, watch},
};
use uuid::Uuid;

const MAX_FRAME: usize = 64 * 1024 * 1024;
const MAX_CONTROL_REQUESTS: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedIdentity {
    pub generation: Uuid,
    pub native_pid: u32,
    pub home: PathBuf,
    pub version: String,
    pub server_info: Value,
}

/// These handles stay within an admitted provider connection. Exposing them
/// over IPC additionally requires the peer and original App ownership proofs.
#[derive(Clone)]
pub struct HostedControl {
    commands: mpsc::Sender<Control>,
    state: watch::Receiver<Option<HostedIdentity>>,
    events: Arc<broadcast::Sender<Value>>,
}

enum Control {
    Pending {
        generation: Uuid,
        reply: oneshot::Sender<Result<Value, AppServerError>>,
    },
    Request {
        generation: Uuid,
        method: String,
        params: Value,
        execution: bool,
        reply: oneshot::Sender<Result<Value, AppServerError>>,
    },
    Respond {
        generation: Uuid,
        id: Value,
        thread: Uuid,
        turn: String,
        result: Value,
        reply: oneshot::Sender<Result<Value, AppServerError>>,
    },
}

impl HostedControl {
    pub async fn pending_requests(&self, generation: Uuid) -> Result<Vec<Value>, AppServerError> {
        let (reply, receiver) = oneshot::channel();
        let value = self
            .dispatch(
                Control::Pending { generation, reply },
                receiver,
                Duration::from_secs(5),
            )
            .await?;
        value
            .as_array()
            .cloned()
            .ok_or_else(|| AppServerError::Protocol("原生审批快照无效".into()))
    }
    pub async fn wait_for_ready(
        &self,
        timeout: Duration,
    ) -> Result<HostedIdentity, AppServerError> {
        let mut state = self.state.clone();
        tokio::time::timeout(timeout, state.wait_for(Option::is_some))
            .await
            .map_err(|_| AppServerError::NotSent("原 App 尚未完成初始化".into()))?
            .map_err(|_| AppServerError::NotSent("原 App 连接已关闭".into()))?
            .clone()
            .ok_or_else(|| AppServerError::NotSent("原 App 身份尚未确认".into()))
    }

    pub fn identity(&self) -> Option<HostedIdentity> {
        self.state.borrow().clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    pub async fn request(
        &self,
        expected: Uuid,
        method: &str,
        params: Value,
        execution: bool,
        timeout: Duration,
    ) -> Result<Value, AppServerError> {
        let (reply, receiver) = oneshot::channel();
        let command = Control::Request {
            generation: expected,
            method: method.to_owned(),
            params,
            execution,
            reply,
        };
        self.dispatch(command, receiver, timeout).await
    }

    pub async fn respond(
        &self,
        expected: Uuid,
        id: Value,
        thread: Uuid,
        turn: String,
        result: Value,
        timeout: Duration,
    ) -> Result<Value, AppServerError> {
        let (reply, receiver) = oneshot::channel();
        let command = Control::Respond {
            generation: expected,
            id,
            thread,
            turn,
            result,
            reply,
        };
        self.dispatch(command, receiver, timeout).await
    }

    async fn dispatch(
        &self,
        command: Control,
        receiver: oneshot::Receiver<Result<Value, AppServerError>>,
        timeout: Duration,
    ) -> Result<Value, AppServerError> {
        if !self.commands.is_closed() {
            self.commands
                .try_send(command)
                .map_err(|_| AppServerError::NotSent("Hosted Desktop 请求队列不可用".into()))?;
        } else {
            return Err(AppServerError::NotSent("Hosted Desktop 连接已关闭".into()));
        }
        tokio::time::timeout(timeout, receiver)
            .await
            .map_err(|_| {
                AppServerError::UnknownResult("原生操作结果尚未确认，不会重复提交".into())
            })?
            .map_err(|_| AppServerError::UnknownResult("原生连接已关闭，操作结果尚未确认".into()))?
    }
}

/// A started host still requires an OS-verified original App and native child.
/// The PID/home proof here cross-checks the protocol on the already-owned pipe;
/// it does not replace those outer process and directory identity checks.
pub struct StdioHost {
    router: Router,
    commands: mpsc::Receiver<Control>,
    state: watch::Sender<Option<HostedIdentity>>,
    events: Arc<broadcast::Sender<Value>>,
}

impl StdioHost {
    pub fn new(home: PathBuf, native_pid: u32, execution: bool) -> (Self, HostedControl) {
        let (commands, receiver) = mpsc::channel(MAX_CONTROL_REQUESTS);
        let (state, state_receiver) = watch::channel(None);
        let events = Arc::new(broadcast::channel(128).0);
        (
            Self {
                router: Router::new(home, native_pid, execution),
                commands: receiver,
                state,
                events: events.clone(),
            },
            HostedControl {
                commands,
                state: state_receiver,
                events,
            },
        )
    }

    pub async fn forward<A, W, N, S>(
        mut self,
        app_input: A,
        mut app_output: W,
        native_input: N,
        mut native_output: S,
    ) -> io::Result<()>
    where
        A: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
        N: AsyncRead + Unpin,
        S: AsyncWrite + Unpin,
    {
        let mut app = Frames::new(app_input);
        let mut native = Frames::new(native_input);
        let mut pending: HashMap<u64, oneshot::Sender<Result<Value, AppServerError>>> =
            HashMap::new();
        let mut controls_open = true;
        let result = async {
            loop {
                pending.retain(|ticket, reply| {
                    if reply.is_closed() {
                        self.router.abandon(*ticket);
                        false
                    } else {
                        true
                    }
                });
                let actions = tokio::select! {
                    message = app.next() => {
                        let Some(value) = message? else { break; };
                        self.router.route_app(value).map_err(protocol_io)?
                    }
                    message = native.next() => {
                        let Some(value) = message? else { break; };
                        self.router.route_native(value).map_err(protocol_io)?
                    }
                    command = self.commands.recv(), if controls_open => {
                        match command {
                            None => { controls_open = false; Vec::new() }
                            Some(Control::Pending { generation, reply }) => {
                                let _ = reply.send(self.router.pending_requests(generation).map(Value::Array));
                                Vec::new()
                            }
                            Some(Control::Request { generation, method, params, execution, reply }) => {
                                if reply.is_closed() { continue; }
                                match self.router.request(generation, &method, params, execution) {
                                    Ok((ticket, value)) => {
                                        pending.insert(ticket, reply);
                                        vec![Action::Native(value)]
                                    }
                                    Err(error) => { let _ = reply.send(Err(error)); Vec::new() }
                                }
                            }
                            Some(Control::Respond { generation, id, thread, turn, result, reply }) => {
                                if reply.is_closed() { continue; }
                                match self.router.respond(generation, id, thread, &turn, result) {
                                    Ok(value) => {
                                        // Consume before dispatch; a partial write remains unknown.
                                        match write_frame(&mut native_output, &value).await {
                                            Ok(()) => { let _ = reply.send(Ok(Value::Null)); }
                                            Err(error) => {
                                                let _ = reply.send(Err(AppServerError::UnknownResult("原生审批响应结果尚未确认".into())));
                                                return Err(error);
                                            }
                                        }
                                        Vec::new()
                                    }
                                    Err(error) => { let _ = reply.send(Err(error)); Vec::new() }
                                }
                            }
                        }
                    }
                };
                for action in actions {
                    match action {
                        Action::Native(value) => write_frame(&mut native_output, &value).await?,
                        Action::App(value) => write_frame(&mut app_output, &value).await?,
                        Action::Reply(ticket, result) => {
                            if let Some(reply) = pending.remove(&ticket) { let _ = reply.send(result); }
                        }
                        Action::Event(value) => { let _ = self.events.send(value); }
                        Action::Identity(identity) => { self.state.send_replace(identity); }
                        Action::Invalidate => {
                            for (_, reply) in pending.drain() {
                                let _ = reply.send(Err(AppServerError::UnknownResult("原 App 初始化代次已变化".into())));
                            }
                        }
                    }
                }
            }
            Ok(())
        }.await;
        self.state.send_replace(None);
        for (_, reply) in pending {
            let _ = reply.send(Err(AppServerError::UnknownResult(
                "原生连接已关闭，操作结果尚未确认".into(),
            )));
        }
        // Ending a private controller alone never reaches this cleanup path.
        let _ = native_output.shutdown().await;
        let _ = app_output.shutdown().await;
        result
    }
}

fn protocol_io(error: AppServerError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Hosted frame exceeds limit",
        ));
    }
    writer.write_all(&bytes).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await
}

/// Accumulated bytes live across select cancellation, including partial lines.
struct Frames<R> {
    reader: BufReader<R>,
    bytes: Vec<u8>,
    limit: usize,
}
impl<R: AsyncRead + Unpin> Frames<R> {
    fn new(input: R) -> Self {
        Self::with_limit(input, MAX_FRAME)
    }
    fn with_limit(input: R, limit: usize) -> Self {
        Self {
            reader: BufReader::new(input),
            bytes: Vec::new(),
            limit,
        }
    }
    async fn next(&mut self) -> io::Result<Option<Value>> {
        loop {
            let buffer = self.reader.fill_buf().await?;
            if buffer.is_empty() {
                return if self.bytes.is_empty() {
                    Ok(None)
                } else {
                    self.parse().map(Some)
                };
            }
            let newline = buffer.iter().position(|byte| *byte == b'\n');
            let length = newline.map_or(buffer.len(), |offset| offset + 1);
            if self.bytes.len().saturating_add(length) > self.limit + 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Hosted frame exceeds limit",
                ));
            }
            self.bytes.extend_from_slice(&buffer[..length]);
            self.reader.consume(length);
            if newline.is_some() {
                return self.parse().map(Some);
            }
        }
    }
    fn parse(&mut self) -> io::Result<Value> {
        let bytes = std::mem::take(&mut self.bytes);
        if bytes.len() > self.limit
            && !(bytes.len() == self.limit + 1 && bytes.last() == Some(&b'\n'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Hosted frame exceeds limit",
            ));
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(protocol_json)?;
        if !value.is_object() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Hosted frame is not an object",
            ));
        }
        Ok(value)
    }
}
fn protocol_json(_: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Hosted frame is not valid JSON")
}
#[cfg(test)]
mod native;
#[cfg(test)]
mod tests;
