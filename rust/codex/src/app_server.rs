use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fmt,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex as StdMutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{Mutex, Notify, Semaphore, broadcast, oneshot, watch},
    task::JoinHandle,
    time::{Instant, sleep_until, timeout},
};
use uuid::Uuid;
mod client;
pub use client::AppServerClient;

const MAX_OUTBOUND_MESSAGE: usize = 16 * 1024 * 1024;
const MAX_INBOUND_MESSAGE: usize = 64 * 1024 * 1024;
const MAX_WEBSOCKET_FRAME: usize = 16 * 1024 * 1024;
const MAX_HANDSHAKE_HEADER: usize = 8192;
const MAX_PENDING_REQUESTS: usize = 128;
const WEBSOCKET_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
pub(crate) static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

// Both control-socket and stdio connections negotiate the same app-server
// contract. The first userAgent token reports the daemon's own build.
pub(crate) fn current_server_version(info: &Value) -> Option<&str> {
    let agent = info["userAgent"].as_str()?;
    let (name, tail) = agent.split_once('/')?;
    if name.is_empty()
        || name.starts_with(' ')
        || agent.chars().any(char::is_control)
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.- ".contains(&b))
    {
        return None;
    }
    let raw = tail.split(' ').next().filter(|v| v.len() <= 128)?;
    // The marker is diagnostic. The handshake schema and capabilities are the
    // protocol contract, so product versions are not compatibility gates.
    semver::Version::parse(raw).ok()?;
    Some(raw)
}

// A proxy and the OS peer probe open different connections. Bind the protocol
// exchange to the process we actually inspected, never to the proxy itself.
pub(crate) fn matches_server_process(diagnostics: &Value, pid: u32) -> bool {
    pid != 0 && diagnostics["process"]["id"].as_u64() == Some(u64::from(pid))
}

#[test]
fn diagnostics_must_identify_the_exact_native_process() {
    let current = json!({"process":{"id":27},"gauges":[]});
    assert!(matches_server_process(&current, 27));
    assert!(!matches_server_process(&current, 28));
    assert!(!matches_server_process(&json!({"pid":27}), 27));
    for id in [json!(null), json!("27"), json!(-1), json!(4294967323u64)] {
        assert!(!matches_server_process(&json!({"process":{"id":id}}), 27));
    }
    assert!(!matches_server_process(&json!({"process":{"id":0}}), 0));
}

#[test]
fn daemon_version_metadata_does_not_impose_a_release_floor() {
    for agent in [
        "codex-tui/0.180.0 (Windows)",
        "client/0.179.9",
        "client/0.180.0-alpha.4",
        "client/0.181.0-alpha.1",
        "Codex Desktop/0.180.1",
        "codex_mobile_bridge/0.180.0-alpha.5.1 (Windows)",
    ] {
        assert!(current_server_version(&json!({"userAgent":agent})).is_some());
    }
    let decorated = json!({"userAgent":"Codex Desktop/0.180.0 (Windows) editor/0.164.0"});
    assert_eq!(current_server_version(&decorated), Some("0.180.0"));
    for agent in [
        " client/0.180.0",
        "client/ 0.180.0",
        "client/0.180.0\nother",
        "client/dev",
        "/0.180.0",
    ] {
        assert!(current_server_version(&json!({"userAgent":agent})).is_none());
    }
    assert!(current_server_version(&json!({})).is_none());
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "kind",
    content = "detail",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum AppServerError {
    InvalidArgument(String),
    Spawn(String),
    Handshake(String),
    Protocol(String),
    NotSent(String),
    UnknownResult(String),
    Unsupported(String),
    Server { code: Option<i64>, message: String },
    Closed { generation: u64 },
    StaleGeneration { expected: u64, actual: u64 },
}

impl AppServerError {
    /// True only for known pre-mutation rejections where thread/delete did not run.
    pub fn is_safe_delete_rejection(&self, thread_id: &str) -> bool {
        matches!(self, Self::Unsupported(_))
            || (!thread_id.is_empty()
                && matches!(self, Self::Server { code: Some(-32600), message }
                    if message == &format!("thread {thread_id} already has an active writer")))
    }
}

impl fmt::Display for AppServerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArgument(message)
            | Self::Spawn(message)
            | Self::Handshake(message)
            | Self::Protocol(message)
            | Self::NotSent(message)
            | Self::UnknownResult(message)
            | Self::Unsupported(message) => formatter.write_str(message),
            Self::Server { message, .. } => formatter.write_str(message),
            Self::Closed { generation } => {
                write!(formatter, "connection generation {generation} is closed")
            }
            Self::StaleGeneration { expected, actual } => {
                write!(
                    formatter,
                    "stale connection generation {expected}; current generation is {actual}"
                )
            }
        }
    }
}

impl std::error::Error for AppServerError {}

/// These mutations return an empty JSON object. A different payload cannot
/// establish that the current server acknowledged the requested operation.
pub(crate) fn verify_empty_reply(reply: &Value) -> Result<(), AppServerError> {
    if reply.as_object().is_some_and(|object| object.is_empty()) {
        Ok(())
    } else {
        Err(AppServerError::UnknownResult(
            "Codex 原生写入回执格式无效，结果待核对".into(),
        ))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    Message { generation: u64, value: Value },
    Disconnected { generation: u64, reason: String },
}

#[derive(Clone, Default)]
pub struct RequestCancellation(Arc<CancellationState>);

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    notify: Notify,
}

impl RequestCancellation {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        self.0.notify.notify_waiters();
    }

    pub(crate) async fn cancelled(&self) {
        loop {
            let notified = self.0.notify.notified();
            tokio::pin!(notified);
            if self.0.cancelled.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }
}

type NotificationObserver = Box<dyn Fn(&Value) + Send + Sync>;

struct Connection {
    generation: u64,
    next_id: AtomicU64,
    pending: StdMutex<HashMap<u64, oneshot::Sender<Result<Value, AppServerError>>>>,
    request_slots: Semaphore,
    writer: Mutex<ChildStdin>,
    child: Mutex<Child>,
    closed: AtomicBool,
    shutdown: watch::Sender<bool>,
    incoming: broadcast::Sender<Incoming>,
    observer: OnceLock<NotificationObserver>,
    max_frame: usize,
    reader_task: Mutex<Option<JoinHandle<()>>>,
}

impl Connection {
    async fn close(&self, reason: impl Into<String>) {
        let was_closed = self.closed.swap(true, Ordering::AcqRel);
        let reason = reason.into();
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(AppServerError::UnknownResult(reason.clone())));
        }
        drop(pending);
        if was_closed {
            return;
        }
        let _ = self.shutdown.send(true);
        let _ = self.incoming.send(Incoming::Disconnected {
            generation: self.generation,
            reason,
        });
    }

    async fn send_message(&self, value: &Value) -> Result<(), AppServerError> {
        let bytes = serde_json::to_vec(value)
            .map_err(|error| AppServerError::NotSent(error.to_string()))?;
        if bytes.len() > MAX_OUTBOUND_MESSAGE {
            return Err(AppServerError::NotSent(
                "Codex app-server message exceeds the 16 MiB limit".into(),
            ));
        }
        let mut writer = self.writer.lock().await;
        write_websocket_message(&mut *writer, &bytes, self.max_frame)
            .await
            .map_err(|error| AppServerError::UnknownResult(error.to_string()))
    }

    async fn send_notification(&self, method: &str, params: Value) -> Result<(), AppServerError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(AppServerError::Closed {
                generation: self.generation,
            });
        }
        self.send_message(&json!({"method":method,"params":params}))
            .await
    }

    async fn send_control(&self, opcode: u8, payload: &[u8]) -> Result<(), AppServerError> {
        if payload.len() > 125 {
            return Err(AppServerError::Protocol(
                "Invalid Native WebSocket control frame".into(),
            ));
        }
        let random = Uuid::new_v4();
        let mask = &random.as_bytes()[..4];
        let mut frame = Vec::with_capacity(payload.len() + 6);
        frame.push(0x80 | opcode);
        frame.push(0x80 | payload.len() as u8);
        frame.extend_from_slice(mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(offset, byte)| byte ^ mask[offset % 4]),
        );
        let mut writer = self.writer.lock().await;
        writer.write_all(&frame).await.map_err(io_protocol)?;
        writer.flush().await.map_err(io_protocol)
    }

    async fn resolve_response(&self, value: Value) {
        let Some(id) = value.get("id").and_then(Value::as_u64) else {
            return;
        };
        if !value.get("result").is_some() && !value.get("error").is_some() {
            return;
        }
        let Some(sender) = self
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&id)
        else {
            return;
        };
        if let Some(error) = value.get("error") {
            let code = error.get("code").and_then(Value::as_i64);
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Codex app-server request failed")
                .to_owned();
            let failure = if code == Some(-32601) {
                AppServerError::Unsupported(message)
            } else {
                AppServerError::Server { code, message }
            };
            let _ = sender.send(Err(failure));
        } else if let Some(result) = value.get("result") {
            let _ = sender.send(Ok(result.clone()));
        } else {
            let _ = sender.send(Err(AppServerError::Protocol(
                "Codex app-server response has neither result nor error".into(),
            )));
        }
    }
}

struct NativeClient {
    connection: Arc<Connection>,
    server_info: Value,
}

impl NativeClient {
    pub async fn connect(
        cli: impl AsRef<OsStr>,
        socket_path: &Path,
        codex_home: &Path,
        client_name: &str,
        connect_timeout: Duration,
    ) -> Result<Self, AppServerError> {
        if !socket_path.is_absolute()
            || !socket_path.exists()
            || !codex_home.is_absolute()
            || !codex_home.is_dir()
        {
            return Err(AppServerError::InvalidArgument(
                "Absolute existing Codex home and app-server socket paths are required".into(),
            ));
        }
        if client_name.trim().is_empty() || client_name.len() > 200 {
            return Err(AppServerError::InvalidArgument(
                "Invalid app-server client name".into(),
            ));
        }
        let command = proxy_arguments(socket_path);
        Self::connect_command(
            cli.as_ref(),
            &command,
            connect_timeout,
            client_name,
            Some(codex_home),
            None,
            false,
        )
        .await
    }

    async fn connect_command(
        program: &OsStr,
        arguments: &[&OsStr],
        connect_timeout: Duration,
        client_name: &str,
        codex_home: Option<&Path>,
        environment: Option<(&OsStr, &OsStr)>,
        protocol_on_stderr: bool,
    ) -> Result<Self, AppServerError> {
        let mut command = Command::new(program);
        command
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(if protocol_on_stderr {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(if protocol_on_stderr {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            command.creation_flags(0x0800_0000);
        }
        if let Some(codex_home) = codex_home {
            command.env("CODEX_HOME", codex_home);
        }
        if let Some((name, value)) = environment {
            command.env(name, value);
        }
        let mut child = command
            .spawn()
            .map_err(|error| AppServerError::Spawn(error.to_string()))?;
        let mut writer = child
            .stdin
            .take()
            .ok_or_else(|| AppServerError::Spawn("app-server proxy stdin is unavailable".into()))?;
        let output: Box<dyn AsyncRead + Unpin + Send> = if protocol_on_stderr {
            Box::new(child.stderr.take().ok_or_else(|| {
                AppServerError::Spawn("app-server proxy stderr is unavailable".into())
            })?)
        } else {
            Box::new(child.stdout.take().ok_or_else(|| {
                AppServerError::Spawn("app-server proxy stdout is unavailable".into())
            })?)
        };
        let mut reader = BufReader::new(output);
        let (max_frame, key) = match timeout(
            connect_timeout,
            websocket_handshake(&mut reader, &mut writer),
        )
        .await
        {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                let _ = child.kill().await;
                return Err(error);
            }
            Err(_) => {
                let _ = child.kill().await;
                return Err(AppServerError::Handshake(
                    "Codex app-server WebSocket handshake timed out".into(),
                ));
            }
        };
        drop(key);
        let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        let (shutdown, _) = watch::channel(false);
        let (incoming, _) = broadcast::channel(64);
        let connection = Arc::new(Connection {
            generation,
            next_id: AtomicU64::new(1),
            pending: StdMutex::new(HashMap::new()),
            request_slots: Semaphore::new(MAX_PENDING_REQUESTS),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
            closed: AtomicBool::new(false),
            shutdown,
            incoming,
            observer: OnceLock::new(),
            max_frame,
            reader_task: Mutex::new(None),
        });
        let reader_connection = connection.clone();
        let reader_task = tokio::spawn(async move {
            read_loop(reader_connection, reader).await;
        });
        *connection.reader_task.lock().await = Some(reader_task);
        let mut client = Self {
            connection,
            server_info: Value::Null,
        };
        let info = client
            .request(
                generation,
                "initialize",
                json!({
                    "clientInfo":{"name":client_name,"version":"1"},
                    "capabilities":{"experimentalApi":true}
                }),
                connect_timeout,
                None,
            )
            .await?;
        if !info
            .get("codexHome")
            .and_then(Value::as_str)
            .is_some_and(|home| !home.is_empty())
        {
            let fields = info
                .as_object()
                .map(|object| {
                    object
                        .keys()
                        .take(16)
                        .map(|key| {
                            if key.len() <= 64 && !key.chars().any(char::is_control) {
                                key.as_str()
                            } else {
                                "<invalid>"
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_else(|| "<non-object>".into());
            client
                .connection
                .close("invalid app-server initialize response")
                .await;
            client.kill_proxy().await;
            return Err(AppServerError::Unsupported(format!(
                "Unexpected app-server initialize response; safe field names: {fields}"
            )));
        }
        if current_server_version(&info).is_none() {
            client
                .connection
                .close("invalid Codex app-server identity marker")
                .await;
            client.kill_proxy().await;
            return Err(AppServerError::Unsupported(
                "Codex app-server 握手缺少有效的服务标识".into(),
            ));
        }
        if let Err(error) = client
            .connection
            .send_notification("initialized", json!({}))
            .await
        {
            client.connection.close(error.to_string()).await;
            client.kill_proxy().await;
            return Err(error);
        }
        client.server_info = info;
        Ok(client)
    }

    pub fn generation(&self) -> u64 {
        self.connection.generation
    }

    #[cfg(windows)]
    pub(crate) async fn proxy_pid(&self) -> Option<u32> {
        self.connection.child.lock().await.id()
    }

    pub fn server_info(&self) -> &Value {
        &self.server_info
    }

    // Apply safety signals in wire order, before resolving a later RPC. The
    // broadcast task can still be waiting for a scheduling slot at that point.
    pub(crate) fn observe_notifications(&self, observer: NotificationObserver) {
        let _ = self.connection.observer.set(observer);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Incoming> {
        self.connection.incoming.subscribe()
    }

    pub fn is_connected(&self) -> bool {
        !self.connection.closed.load(Ordering::Acquire)
    }

    pub async fn respond_to_server_request(
        &self,
        expected_generation: u64,
        request_id: &Value,
        result: Value,
    ) -> Result<(), AppServerError> {
        if expected_generation != self.connection.generation {
            return Err(AppServerError::StaleGeneration {
                expected: expected_generation,
                actual: self.connection.generation,
            });
        }
        if !matches!(request_id, Value::String(_) | Value::Number(_)) {
            return Err(AppServerError::InvalidArgument(
                "Invalid app-server server-request ID".into(),
            ));
        }
        if self.connection.closed.load(Ordering::Acquire) {
            return Err(AppServerError::Closed {
                generation: self.connection.generation,
            });
        }
        self.connection
            .send_message(&json!({"id":request_id,"result":result}))
            .await
    }

    pub async fn request(
        &self,
        expected_generation: u64,
        method: &str,
        params: Value,
        request_timeout: Duration,
        cancellation: Option<&RequestCancellation>,
    ) -> Result<Value, AppServerError> {
        if expected_generation != self.connection.generation {
            return Err(AppServerError::StaleGeneration {
                expected: expected_generation,
                actual: self.connection.generation,
            });
        }
        if self.connection.closed.load(Ordering::Acquire) {
            return Err(AppServerError::NotSent(
                "Codex app-server connection is closed".into(),
            ));
        }
        if method.is_empty() || method.len() > 256 {
            return Err(AppServerError::NotSent("Invalid app-server method".into()));
        }
        let request_id = self.connection.next_id.fetch_add(1, Ordering::Relaxed);
        if request_id == u64::MAX {
            self.connection
                .close("app-server request ID space exhausted")
                .await;
            self.kill_proxy().await;
            return Err(AppServerError::NotSent(
                "app-server request ID space exhausted".into(),
            ));
        }
        let message = json!({"id":request_id,"method":method,"params":params});
        let bytes = serde_json::to_vec(&message)
            .map_err(|error| AppServerError::NotSent(error.to_string()))?;
        if bytes.len() > MAX_OUTBOUND_MESSAGE {
            return Err(AppServerError::NotSent(
                "Codex app-server message exceeds the 16 MiB limit".into(),
            ));
        }
        let _request_slot = self.connection.request_slots.try_acquire().map_err(|_| {
            AppServerError::NotSent("Codex app-server request capacity is full".into())
        })?;
        let deadline = Instant::now() + request_timeout;
        let mut writer = tokio::select! {
            result = timeout_at_deadline(deadline, self.connection.writer.lock()) => {
                match result {
                    Ok(writer) => writer,
                    Err(()) => return Err(AppServerError::NotSent("Codex app-server write queue timed out".into())),
                }
            }
            _ = cancel_wait(cancellation) => return Err(AppServerError::NotSent("Codex app-server request cancelled before send".into())),
            _ = connection_closed(self.connection.shutdown.subscribe()) => {
                return Err(AppServerError::NotSent("Codex app-server connection is closed".into()));
            }
        };
        if self.connection.closed.load(Ordering::Acquire) {
            return Err(AppServerError::NotSent(
                "Codex app-server connection is closed".into(),
            ));
        }
        if deadline <= Instant::now() {
            return Err(AppServerError::NotSent(
                "Codex app-server request timed out before send".into(),
            ));
        }
        if cancellation.is_some_and(|token| token.0.cancelled.load(Ordering::Acquire)) {
            return Err(AppServerError::NotSent(
                "Codex app-server request cancelled before send".into(),
            ));
        }
        let (sender, mut receiver) = oneshot::channel();
        self.connection
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(request_id, sender);
        let _pending = PendingGuard {
            connection: self.connection.clone(),
            id: request_id,
        };
        let write_interrupted = format!(
            "Codex app-server request send interrupted for {method}; request result is unknown"
        );
        let send_result = tokio::select! {
            biased;
            result = write_websocket_message(&mut *writer, &bytes, self.connection.max_frame) => Some(result),
            _ = sleep_until(deadline) => None,
            _ = cancel_wait(cancellation) => None,
            _ = connection_closed(self.connection.shutdown.subscribe()) => None,
        };
        drop(writer);
        match send_result {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                self.connection.close(error.to_string()).await;
                self.kill_proxy().await;
                return Err(AppServerError::UnknownResult(error.to_string()));
            }
            None => {
                self.connection.close(write_interrupted.clone()).await;
                self.kill_proxy().await;
                return Err(AppServerError::UnknownResult(write_interrupted));
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        // Keep a reply already delivered by the reader even if EOF is ready too.
        tokio::select! {
            biased;
            result = timeout(remaining, &mut receiver) => match result {
                Ok(Ok(value)) => value,
                Ok(Err(_)) => Err(AppServerError::UnknownResult("Codex app-server connection closed; request result is unknown".into())),
                Err(_) => Err(AppServerError::UnknownResult(format!("Codex app-server response timed out for {method}; request may have completed"))),
            },
            _ = cancel_wait(cancellation) => Err(AppServerError::UnknownResult(format!("Codex app-server request cancelled after send for {method}; request result is unknown"))),
            _ = connection_closed(self.connection.shutdown.subscribe()) => Err(AppServerError::UnknownResult("Codex app-server connection closed; request result is unknown".into())),
        }
    }

    pub async fn close(&self) {
        self.connection
            .close("Codex app-server connection closed; request result is unknown")
            .await;
        self.kill_proxy().await;
    }

    async fn kill_proxy(&self) {
        let mut child = self.connection.child.lock().await;
        if child.try_wait().ok().flatten().is_none() {
            let _ = timeout(Duration::from_secs(2), child.kill()).await;
        }
    }
}

fn proxy_arguments(socket_path: &Path) -> [&OsStr; 4] {
    [
        OsStr::new("app-server"),
        OsStr::new("proxy"),
        OsStr::new("--sock"),
        socket_path.as_os_str(),
    ]
}

impl Drop for NativeClient {
    fn drop(&mut self) {
        self.connection.closed.store(true, Ordering::Release);
        let _ = self.connection.shutdown.send(true);
        if let Ok(mut child) = self.connection.child.try_lock() {
            let _ = child.start_kill();
        }
    }
}

struct PendingGuard {
    connection: Arc<Connection>,
    id: u64,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.connection
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.id);
    }
}

async fn timeout_at_deadline<F: std::future::Future>(
    deadline: Instant,
    future: F,
) -> Result<F::Output, ()> {
    tokio::select! {
        result = future => Ok(result),
        _ = sleep_until(deadline) => Err(()),
    }
}

async fn cancel_wait(cancellation: Option<&RequestCancellation>) {
    match cancellation {
        Some(token) => token.cancelled().await,
        None => std::future::pending::<()>().await,
    }
}

async fn connection_closed(mut receiver: watch::Receiver<bool>) {
    if *receiver.borrow() {
        return;
    }
    let _ = receiver.changed().await;
}

async fn websocket_handshake<R, W>(
    reader: &mut R,
    writer: &mut W,
) -> Result<(usize, String), AppServerError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let key = base64_encode(Uuid::new_v4().as_bytes());
    let request = format!(
        "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    writer
        .write_all(request.as_bytes())
        .await
        .map_err(|error| AppServerError::Handshake(error.to_string()))?;
    writer
        .flush()
        .await
        .map_err(|error| AppServerError::Handshake(error.to_string()))?;
    let mut header = Vec::new();
    let mut byte = [0];
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() >= MAX_HANDSHAKE_HEADER {
            return Err(AppServerError::Handshake(
                "Codex app-server WebSocket response headers are too large".into(),
            ));
        }
        reader
            .read_exact(&mut byte)
            .await
            .map_err(|error| AppServerError::Handshake(error.to_string()))?;
        header.push(byte[0]);
    }
    let header = std::str::from_utf8(&header)
        .map_err(|error| AppServerError::Handshake(error.to_string()))?;
    let mut lines = header.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let expected = websocket_accept(&key);
    let mut accepted = None;
    let mut upgrade = false;
    let mut connection = false;
    let mut max_frame = MAX_WEBSOCKET_FRAME;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("sec-websocket-accept") {
            if accepted.is_some() {
                return Err(AppServerError::Handshake(
                    "Codex app-server returned duplicate WebSocket accept headers".into(),
                ));
            }
            accepted = Some(value.trim());
        } else if name.eq_ignore_ascii_case("upgrade") {
            upgrade |= header_has_token(value, "websocket");
        } else if name.eq_ignore_ascii_case("connection") {
            connection |= header_has_token(value, "upgrade");
        } else if name.eq_ignore_ascii_case("x-codex-websocket-max-unfragmented-message-bytes") {
            let limit = value.trim().parse::<usize>().map_err(|_| {
                AppServerError::Unsupported("Invalid Native WebSocket frame limit".into())
            })?;
            if limit == 0 {
                return Err(AppServerError::Unsupported(
                    "Invalid Native WebSocket frame limit".into(),
                ));
            }
            max_frame = max_frame.min(limit);
        }
    }
    if !status.starts_with("HTTP/1.1 101 ") && !status.starts_with("HTTP/1.0 101 ") {
        return Err(AppServerError::Handshake(
            "Codex app-server rejected the WebSocket upgrade".into(),
        ));
    }
    if !upgrade || !connection {
        return Err(AppServerError::Handshake(
            "Codex app-server omitted WebSocket upgrade headers".into(),
        ));
    }
    if accepted != Some(expected.as_str()) {
        return Err(AppServerError::Handshake(
            "Codex app-server WebSocket accept header did not match".into(),
        ));
    }
    Ok((max_frame, key))
}

fn header_has_token(value: &str, expected: &str) -> bool {
    value
        .split(',')
        .any(|part| part.trim().eq_ignore_ascii_case(expected))
}

fn websocket_accept(key: &str) -> String {
    let mut bytes = key.as_bytes().to_vec();
    bytes.extend_from_slice(WEBSOCKET_GUID.as_bytes());
    base64_encode(&sha1(&bytes))
}

async fn read_loop<R>(connection: Arc<Connection>, mut reader: R)
where
    R: AsyncRead + Unpin,
{
    let result = loop {
        match read_websocket_message(&mut reader, &connection).await {
            Ok(Some(message)) => match serde_json::from_slice::<Value>(&message) {
                Ok(value) if value.is_object() => {
                    if value.get("id").and_then(Value::as_u64).is_some()
                        && (value.get("result").is_some() || value.get("error").is_some())
                    {
                        connection.resolve_response(value).await;
                    } else {
                        if let Some(observe) = connection.observer.get() {
                            observe(&value);
                        }
                        let _ = connection.incoming.send(Incoming::Message {
                            generation: connection.generation,
                            value,
                        });
                    }
                }
                Ok(_) => break Err("Codex app-server JSON-RPC frame must be an object".to_owned()),
                Err(error) => {
                    break Err(format!("Invalid Codex app-server JSON-RPC frame: {error}"));
                }
            },
            Ok(None) => break Ok(()),
            Err(error) => break Err(error.to_string()),
        }
    };
    connection
        .close(match result {
            Ok(()) => "Codex app-server connection closed".into(),
            Err(error) => error,
        })
        .await;
}

async fn read_websocket_message<R>(
    reader: &mut R,
    connection: &Connection,
) -> Result<Option<Vec<u8>>, AppServerError>
where
    R: AsyncRead + Unpin,
{
    let mut message = Vec::new();
    let mut fragmented = false;
    let mut ignoring_binary = false;
    loop {
        let mut header = [0; 2];
        match reader.read_exact(&mut header).await {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(AppServerError::Protocol(error.to_string())),
        }
        let fin = header[0] & 0x80 != 0;
        let opcode = header[0] & 0x0f;
        let masked = header[1] & 0x80 != 0;
        let mut length = (header[1] & 0x7f) as u64;
        if header[0] & 0x70 != 0 || masked || length >= (1_u64 << 63) {
            return Err(AppServerError::Protocol(
                "Invalid Native WebSocket frame".into(),
            ));
        }
        match length {
            126 => {
                let mut extended = [0; 2];
                reader
                    .read_exact(&mut extended)
                    .await
                    .map_err(io_protocol)?;
                length = u16::from_be_bytes(extended) as u64;
                if length < 126 {
                    return Err(AppServerError::Protocol(
                        "Non-canonical WebSocket frame length".into(),
                    ));
                }
            }
            127 => {
                let mut extended = [0; 8];
                reader
                    .read_exact(&mut extended)
                    .await
                    .map_err(io_protocol)?;
                length = u64::from_be_bytes(extended);
                if length <= u16::MAX as u64 || length >= (1_u64 << 63) {
                    return Err(AppServerError::Protocol(
                        "Invalid WebSocket frame length".into(),
                    ));
                }
            }
            _ => {}
        }
        if matches!(opcode, 8..=10) {
            if !fin || length > 125 {
                return Err(AppServerError::Protocol(
                    "Invalid Native WebSocket control frame".into(),
                ));
            }
            let mut control = vec![0; length as usize];
            reader.read_exact(&mut control).await.map_err(io_protocol)?;
            match opcode {
                8 => {
                    connection.send_control(8, &control).await?;
                    return Ok(None);
                }
                9 => {
                    connection.send_control(10, &control).await?;
                    continue;
                }
                10 => continue,
                _ => unreachable!(),
            }
        }
        if length > MAX_WEBSOCKET_FRAME as u64 {
            return Err(AppServerError::Protocol(
                "Native WebSocket frame is too large".into(),
            ));
        }
        if opcode == 2 && !fragmented && !ignoring_binary {
            ignoring_binary = !fin;
            discard_exact(reader, length).await?;
            if fin {
                continue;
            }
            continue;
        }
        if opcode == 0 && ignoring_binary {
            discard_exact(reader, length).await?;
            ignoring_binary = !fin;
            continue;
        }
        if opcode == 1 {
            if fragmented || ignoring_binary {
                return Err(AppServerError::Protocol(
                    "Invalid Native WebSocket text fragment".into(),
                ));
            }
            fragmented = !fin;
        } else if opcode == 0 {
            if !fragmented {
                return Err(AppServerError::Protocol(
                    "Unexpected Native WebSocket continuation".into(),
                ));
            }
            fragmented = !fin;
        } else {
            return Err(AppServerError::Protocol(format!(
                "Invalid Native WebSocket data opcode {opcode}"
            )));
        }
        if message.len().saturating_add(length as usize) > MAX_INBOUND_MESSAGE {
            return Err(AppServerError::Protocol(
                "Native WebSocket message exceeds the 64 MiB limit".into(),
            ));
        }
        let start = message.len();
        message.resize(start + length as usize, 0);
        reader
            .read_exact(&mut message[start..])
            .await
            .map_err(io_protocol)?;
        if fin {
            return Ok(Some(message));
        }
    }
}

async fn discard_exact<R>(reader: &mut R, mut length: u64) -> Result<(), AppServerError>
where
    R: AsyncRead + Unpin,
{
    let mut buffer = [0; 8192];
    while length > 0 {
        let amount = usize::try_from(length.min(buffer.len() as u64)).unwrap();
        reader
            .read_exact(&mut buffer[..amount])
            .await
            .map_err(io_protocol)?;
        length -= amount as u64;
    }
    Ok(())
}

async fn write_websocket_message<W>(
    writer: &mut W,
    message: &[u8],
    max_frame: usize,
) -> Result<(), AppServerError>
where
    W: AsyncWrite + Unpin,
{
    if message.len() > MAX_OUTBOUND_MESSAGE || max_frame == 0 {
        return Err(AppServerError::NotSent(
            "Invalid or oversized app-server message".into(),
        ));
    }
    for (index, chunk) in message.chunks(max_frame).enumerate() {
        let opcode = if index == 0 { 1 } else { 0 };
        let fin = (index + 1) * max_frame >= message.len();
        let random = Uuid::new_v4();
        let mask = &random.as_bytes()[..4];
        let mut frame = Vec::with_capacity(chunk.len() + 14);
        frame.push(opcode | if fin { 0x80 } else { 0 });
        match chunk.len() {
            length @ 0..=125 => frame.push(0x80 | length as u8),
            length @ 126..=65535 => {
                frame.push(0xfe);
                frame.extend_from_slice(&(length as u16).to_be_bytes());
            }
            length => {
                frame.push(0xff);
                frame.extend_from_slice(&(length as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(mask);
        frame.extend(
            chunk
                .iter()
                .enumerate()
                .map(|(offset, byte)| byte ^ mask[offset % 4]),
        );
        writer.write_all(&frame).await.map_err(io_protocol)?;
    }
    writer.flush().await.map_err(io_protocol)
}

fn io_protocol(error: std::io::Error) -> AppServerError {
    AppServerError::Protocol(error.to_string())
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or_default();
        let third = chunk.get(2).copied().unwrap_or_default();
        output.push(TABLE[(first >> 2) as usize] as char);
        output.push(TABLE[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(third & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn sha1(input: &[u8]) -> [u8; 20] {
    let mut message = input.to_vec();
    let bit_length = (message.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_length.to_be_bytes());
    let mut state = [
        0x67452301_u32,
        0xefcdab89,
        0x98badcfe,
        0x10325476,
        0xc3d2e1f0,
    ];
    let (blocks, _) = message.as_chunks::<64>();
    for block in blocks {
        let mut words = [0_u32; 80];
        for (index, word) in words.iter_mut().take(16).enumerate() {
            let offset = index * 4;
            *word = u32::from_be_bytes([
                block[offset],
                block[offset + 1],
                block[offset + 2],
                block[offset + 3],
            ]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (index, word) in words.iter().enumerate() {
            let (function, constant) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5a827999),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(function)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut digest = [0; 20];
    for (index, word) in state.into_iter().enumerate() {
        let offset = index * 4;
        digest[offset..offset + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        sync::OnceLock,
    };

    static CHILD_MODE: OnceLock<bool> = OnceLock::new();

    #[test]
    fn delete_rejection_matches_only_unsupported_or_exact_active_writer() {
        assert!(AppServerError::Unsupported("missing".into()).is_safe_delete_rejection("thread-a"));
        let busy = AppServerError::Server {
            code: Some(-32600),
            message: "thread thread-a already has an active writer".into(),
        };
        assert!(busy.is_safe_delete_rejection("thread-a"));
        assert!(!busy.is_safe_delete_rejection("thread-b"));
        assert!(
            !AppServerError::Server {
                code: Some(-32600),
                message: "cleanup failed".into()
            }
            .is_safe_delete_rejection("thread-a")
        );
        assert!(
            !AppServerError::UnknownResult("timed out".into()).is_safe_delete_rejection("thread-a")
        );
    }

    #[test]
    fn missing_socket_rejected_before_spawning_a_proxy() {
        let home = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = rt.block_on(AppServerClient::connect(
            home.path().join("nonexistent-fixture"),
            &home.path().join("missing.sock"),
            home.path(),
            "fixture",
            Duration::from_secs(1),
        ));
        assert!(matches!(result, Err(AppServerError::InvalidArgument(_))));
    }

    #[test]
    fn direct_codex_uses_only_the_current_socket_proxy_command() {
        let socket = Path::new("/home/fixture/.codex/app-server-control/app-server-control.sock");
        assert_eq!(
            proxy_arguments(socket),
            [
                OsStr::new("app-server"),
                OsStr::new("proxy"),
                OsStr::new("--sock"),
                socket.as_os_str(),
            ]
        );
    }

    #[test]
    fn fake_proxy_helper() {
        let helper_mode =
            *CHILD_MODE.get_or_init(|| std::env::var_os("CMB_FAKE_APP_SERVER_PROXY").is_some());
        if !helper_mode {
            return;
        }
        if let Err(error) = fake_proxy() {
            eprintln!("fake app-server proxy failed: {error}");
            std::process::exit(1);
        }
    }

    #[tokio::test]
    async fn fake_subprocess_uses_native_websocket_json_rpc_contract_and_never_retries_unknown_results()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let socket = directory.path().join("codex-control.sock");
        std::fs::write(&socket, b"fake socket marker")?;
        let executable = std::env::current_exe()?;
        let arguments = [
            OsStr::new("--exact"),
            OsStr::new("app_server::tests::fake_proxy_helper"),
            OsStr::new("--quiet"),
        ];
        let native = NativeClient::connect_command(
            executable.as_os_str(),
            &arguments,
            Duration::from_secs(3),
            "bridge-rust-test",
            Some(directory.path()),
            Some((OsStr::new("CMB_FAKE_APP_SERVER_PROXY"), OsStr::new("1"))),
            true,
        )
        .await?;
        let connection = native.connection.clone();
        let client = Arc::new(AppServerClient::from_native(native));
        assert_eq!(
            client.server_info()["codexHome"],
            directory.path().to_string_lossy().as_ref()
        );
        let generation = client.generation();
        let mut incoming = client.subscribe();
        assert!(matches!(
            client
                .request(
                    generation + 1,
                    "fixture/stale",
                    json!({}),
                    Duration::from_secs(1),
                    None
                )
                .await,
            Err(AppServerError::StaleGeneration { .. })
        ));
        let already_cancelled = RequestCancellation::default();
        already_cancelled.cancel();
        assert!(matches!(
            client
                .request(
                    generation,
                    "fixture/not-sent",
                    json!({}),
                    Duration::from_secs(1),
                    Some(&already_cancelled),
                )
                .await,
            Err(AppServerError::NotSent(_))
        ));
        assert!(matches!(
            client
                .respond_to_server_request(generation + 1, &json!("stale-request"), json!({}))
                .await,
            Err(AppServerError::StaleGeneration { .. })
        ));
        assert!(matches!(
            client
                .respond_to_server_request(generation, &json!(true), json!({}))
                .await,
            Err(AppServerError::InvalidArgument(_))
        ));

        let (first, second) = tokio::join!(
            client.request(
                generation,
                "fixture/first",
                json!({}),
                Duration::from_secs(2),
                None
            ),
            client.request(
                generation,
                "fixture/second",
                json!({}),
                Duration::from_secs(2),
                None
            ),
        );
        assert_eq!(first?["method"], "fixture/first");
        assert_eq!(second?["method"], "fixture/second");

        let request_client = client.clone();
        let bidirectional = tokio::spawn(async move {
            request_client
                .request(
                    generation,
                    "fixture/bidirectional",
                    json!({}),
                    Duration::from_secs(2),
                    None,
                )
                .await
        });
        let numeric_server_request = incoming.recv().await?;
        let numeric_request_id = match numeric_server_request {
            Incoming::Message {
                generation: incoming_generation,
                value,
            } if incoming_generation == generation
                && value["method"] == "item/commandExecution/requestApproval" =>
            {
                value["id"].clone()
            }
            unexpected => return Err(format!("unexpected server request: {unexpected:?}").into()),
        };
        assert!(numeric_request_id.is_number());
        client
            .respond_to_server_request(
                generation,
                &numeric_request_id,
                json!({"decision":"accept"}),
            )
            .await?;

        let string_server_request = incoming.recv().await?;
        let string_request_id = match string_server_request {
            Incoming::Message {
                generation: incoming_generation,
                value,
            } if incoming_generation == generation
                && value["method"] == "fixture/stringServerRequest" =>
            {
                value["id"].clone()
            }
            unexpected => return Err(format!("unexpected server request: {unexpected:?}").into()),
        };
        assert_eq!(string_request_id, json!("server-request:001"));
        client
            .respond_to_server_request(
                generation,
                &string_request_id,
                json!({"decision":"decline"}),
            )
            .await?;
        assert_eq!(bidirectional.await??["method"], "fixture/bidirectional");

        let timeout_error = client
            .request(
                generation,
                "fixture/timeout",
                json!({}),
                Duration::from_secs(1),
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(timeout_error, AppServerError::UnknownResult(_)));
        assert!(matches!(
            incoming.recv().await?,
            Incoming::Message { ref value, .. } if value["method"] == "fixture/observed" && value["params"]["name"] == "fixture/timeout"
        ));
        assert_eq!(
            client
                .request(
                    generation,
                    "fixture/after-timeout",
                    json!({}),
                    Duration::from_secs(2),
                    None
                )
                .await?["method"],
            "fixture/after-timeout"
        );
        assert!(matches!(
            incoming.recv().await?,
            Incoming::Message { ref value, .. }
                if value["method"] == "fixture/observed"
                    && value["params"]["name"] == "fixture/after-timeout"
        ));

        let cancellation = RequestCancellation::default();
        let cancel = cancellation.clone();
        let request_client = client.clone();
        let cancelled = tokio::spawn(async move {
            request_client
                .request(
                    generation,
                    "fixture/cancel",
                    json!({}),
                    Duration::from_secs(2),
                    Some(&cancel),
                )
                .await
        });
        assert!(matches!(
            incoming.recv().await?,
            Incoming::Message { ref value, .. } if value["method"] == "fixture/observed" && value["params"]["name"] == "fixture/cancel"
        ));
        // A Windows pipe reader can observe bytes before the asynchronous
        // flush completes. Only cancellation after the flush keeps the proxy.
        drop(connection.writer.lock().await);
        cancellation.cancel();
        assert!(matches!(
            cancelled.await?,
            Err(AppServerError::UnknownResult(reason)) if reason.contains("cancelled after send")
        ));

        let request_client = client.clone();
        let hanging = tokio::spawn(async move {
            request_client
                .request(
                    generation,
                    "fixture/hang",
                    json!({}),
                    Duration::from_secs(5),
                    None,
                )
                .await
        });
        assert!(matches!(
            incoming.recv().await?,
            Incoming::Message { ref value, .. } if value["method"] == "fixture/observed" && value["params"]["name"] == "fixture/hang"
        ));
        client.close().await;
        assert!(matches!(
            hanging.await?,
            Err(AppServerError::UnknownResult(_))
        ));
        Ok(())
    }

    fn fake_proxy() -> std::io::Result<()> {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        let stderr = std::io::stderr();
        let mut writer = stderr.lock();
        let mut request = Vec::new();
        loop {
            let mut byte = [0];
            reader.read_exact(&mut byte)?;
            request.push(byte[0]);
            if request.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&request);
        let key = text
            .lines()
            .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
            .ok_or_else(|| std::io::Error::other("missing websocket key"))?;
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\nX-Codex-WebSocket-Max-Unfragmented-Message-Bytes: 4096\r\n\r\n",
            websocket_accept(key)
        );
        writer.write_all(response.as_bytes())?;
        writer.flush()?;
        let init = fake_read_message(&mut reader)?;
        if init["id"] != 1
            || init["method"] != "initialize"
            || init["params"]["capabilities"]["experimentalApi"] != true
        {
            return Err(std::io::Error::other("invalid initialize request"));
        }
        fake_write_control(&mut writer, 9, b"fixture-ping")?;
        let (opcode, payload) = fake_read_control(&mut reader)?;
        if opcode != 10 || payload != b"fixture-ping" {
            return Err(std::io::Error::other(format!(
                "invalid websocket pong: opcode {opcode}, payload {payload:?}"
            )));
        }
        let codex_home = std::env::var("CODEX_HOME")
            .map_err(|error| std::io::Error::other(format!("missing CODEX_HOME: {error}")))?;
        fake_write_message(
            &mut writer,
            &json!({"id":1,"result":{"codexHome":codex_home,"userAgent":"Codex Desktop/1.0.0"}}),
        )?;
        let initialized = fake_read_message(&mut reader)?;
        if initialized["method"] != "initialized" || initialized.get("id").is_some() {
            return Err(std::io::Error::other("invalid initialized notification"));
        }
        let mut first = None;
        let mut second = None;
        for _ in 0..2 {
            let value = fake_read_message(&mut reader)?;
            match value["method"].as_str() {
                Some("fixture/first") => first = Some(value),
                Some("fixture/second") => second = Some(value),
                _ => return Err(std::io::Error::other("unexpected concurrent request")),
            }
        }
        let first = first.ok_or_else(|| std::io::Error::other("first request missing"))?;
        let second = second.ok_or_else(|| std::io::Error::other("second request missing"))?;
        fake_write_message(
            &mut writer,
            &json!({"id":second["id"],"result":{"method":"fixture/second"}}),
        )?;
        fake_write_message(
            &mut writer,
            &json!({"id":first["id"],"result":{"method":"fixture/first"}}),
        )?;
        let bidirectional = fake_read_message(&mut reader)?;
        if bidirectional["method"] != "fixture/bidirectional" {
            return Err(std::io::Error::other("bidirectional request missing"));
        }
        let bidirectional_id = bidirectional
            .get("id")
            .cloned()
            .ok_or_else(|| std::io::Error::other("bidirectional request ID missing"))?;
        if !bidirectional_id.is_number() {
            return Err(std::io::Error::other("outbound request ID must be numeric"));
        }
        fake_write_message(
            &mut writer,
            &json!({"id":bidirectional_id,"method":"item/commandExecution/requestApproval","params":{"threadId":"fixture-thread","turnId":"turn-1","command":"echo test"}}),
        )?;
        let numeric_response = fake_read_message(&mut reader)?;
        if numeric_response["id"] != bidirectional_id
            || numeric_response["result"] != json!({"decision":"accept"})
        {
            return Err(std::io::Error::other(
                "numeric server-request response did not preserve its ID",
            ));
        }
        let string_request_id = json!("server-request:001");
        fake_write_message(
            &mut writer,
            &json!({"id":string_request_id,"method":"fixture/stringServerRequest","params":{}}),
        )?;
        let string_response = fake_read_message(&mut reader)?;
        if string_response["id"] != string_request_id
            || string_response["result"] != json!({"decision":"decline"})
        {
            return Err(std::io::Error::other(
                "string server-request response did not preserve its ID",
            ));
        }
        fake_write_message(
            &mut writer,
            &json!({"id":bidirectional_id,"result":{"method":"fixture/bidirectional"}}),
        )?;
        // Deliver each delayed response only after the client has abandoned
        // it and sent the next request. This also detects accidental replay.
        let mut delayed = None;
        for expected in [
            "fixture/timeout",
            "fixture/after-timeout",
            "fixture/cancel",
            "fixture/hang",
        ] {
            let value = fake_read_message(&mut reader)?;
            let id = value.get("id").cloned().unwrap_or(Value::Null);
            let method = value["method"].as_str().unwrap_or_default();
            if method != expected {
                return Err(std::io::Error::other(
                    "unexpected or repeated fixture method",
                ));
            }
            if let Some(response) = delayed.take() {
                fake_write_message(&mut writer, &response)?;
            }
            fake_write_message(
                &mut writer,
                &json!({"method":"fixture/observed","params":{"name":method}}),
            )?;
            match method {
                "fixture/timeout" | "fixture/cancel" => {
                    delayed = Some(json!({"id":id,"result":{"method":method}}));
                }
                "fixture/after-timeout" => {
                    fake_write_message(&mut writer, &json!({"id":id,"result":{"method":method}}))?
                }
                "fixture/hang" => loop {
                    let mut byte = [0];
                    if reader.read(&mut byte)? == 0 {
                        return Ok(());
                    }
                },
                _ => return Err(std::io::Error::other("unexpected fixture method")),
            }
        }
        Ok(())
    }

    fn fake_read_message<R: std::io::Read>(reader: &mut R) -> std::io::Result<Value> {
        let mut message = Vec::new();
        let mut fragmented = false;
        loop {
            let mut header = [0; 2];
            reader.read_exact(&mut header)?;
            let fin = header[0] & 0x80 != 0;
            let opcode = header[0] & 0x0f;
            let masked = header[1] & 0x80 != 0;
            let mut length = (header[1] & 0x7f) as u64;
            match length {
                126 => {
                    let mut bytes = [0; 2];
                    reader.read_exact(&mut bytes)?;
                    length = u16::from_be_bytes(bytes) as u64;
                }
                127 => {
                    let mut bytes = [0; 8];
                    reader.read_exact(&mut bytes)?;
                    length = u64::from_be_bytes(bytes);
                }
                _ => {}
            }
            if !masked || length > MAX_OUTBOUND_MESSAGE as u64 {
                return Err(std::io::Error::other("invalid client websocket frame"));
            }
            let mut mask = [0; 4];
            reader.read_exact(&mut mask)?;
            let start = message.len();
            message.resize(start + length as usize, 0);
            reader.read_exact(&mut message[start..])?;
            for (offset, byte) in message[start..].iter_mut().enumerate() {
                *byte ^= mask[offset % 4];
            }
            if !matches!(opcode, 0 | 1)
                || (opcode == 1 && fragmented)
                || (opcode == 0 && !fragmented)
            {
                return Err(std::io::Error::other("invalid client websocket opcode"));
            }
            fragmented = !fin;
            if fin {
                return serde_json::from_slice(&message).map_err(std::io::Error::other);
            }
        }
    }

    fn fake_write_message<W: std::io::Write>(writer: &mut W, value: &Value) -> std::io::Result<()> {
        let message = serde_json::to_vec(value).map_err(std::io::Error::other)?;
        let mut frame = Vec::new();
        frame.push(0x81);
        match message.len() {
            length @ 0..=125 => frame.push(length as u8),
            length @ 126..=65535 => {
                frame.push(126);
                frame.extend_from_slice(&(length as u16).to_be_bytes());
            }
            length => {
                frame.push(127);
                frame.extend_from_slice(&(length as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(&message);
        writer.write_all(&frame)?;
        writer.flush()
    }

    fn fake_write_control<W: std::io::Write>(
        writer: &mut W,
        opcode: u8,
        payload: &[u8],
    ) -> std::io::Result<()> {
        if payload.len() > 125 {
            return Err(std::io::Error::other("invalid control payload"));
        }
        writer.write_all(&[0x80 | opcode, payload.len() as u8])?;
        writer.write_all(payload)?;
        writer.flush()
    }

    fn fake_read_control<R: std::io::Read>(reader: &mut R) -> std::io::Result<(u8, Vec<u8>)> {
        let mut header = [0; 2];
        reader.read_exact(&mut header)?;
        if header[0] & 0x80 == 0 || header[1] & 0x80 == 0 {
            return Err(std::io::Error::other("invalid client control frame"));
        }
        let mut length = (header[1] & 0x7f) as usize;
        if length == 126 {
            let mut extended = [0; 2];
            reader.read_exact(&mut extended)?;
            length = u16::from_be_bytes(extended) as usize;
        } else if length == 127 {
            return Err(std::io::Error::other("oversized client control frame"));
        }
        if length > 125 {
            return Err(std::io::Error::other("oversized client control frame"));
        }
        let mut mask = [0; 4];
        reader.read_exact(&mut mask)?;
        let mut payload = vec![0; length];
        reader.read_exact(&mut payload)?;
        for (offset, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[offset % 4];
        }
        Ok((header[0] & 0x0f, payload))
    }
}
