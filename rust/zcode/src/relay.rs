use crate::http::TerminalTicket;
use crate::{PairStatus, RelayAttempt, RelayOwnerGuard, RelayTermination, RemoteLink};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::fmt;
#[cfg(test)]
use std::net::IpAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::time::{sleep_until, timeout_at};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};
use url::Url;
use zeroize::Zeroizing;

const OFFICIAL_RELAY_ORIGIN: &str = "wss://zcode.z.ai";
const RELAY_PATH: &str = "/api/v1/remote/ws2";
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_TIMEOUT: Duration = Duration::from_secs(180);
const PAIR_POLL_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);

pub type RelaySocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct RelayConnector {
    origin: Url,
    timeout: Duration,
    pair_poll_interval: Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelayError {
    InvalidTimeout,
    InvalidTicket,
    TicketExpired,
    DeviceMismatch,
    AuthenticationFailed,
    PairingRejected,
    TerminalMismatch,
    Kicked,
    RemoteRejected,
    InvalidFrame,
    Timeout,
    HeartbeatTimeout,
    Disconnected,
    TransportFailed,
    OwnerRejected,
}

impl fmt::Display for RelayError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "ZCode Relay 超时配置无效。",
            Self::InvalidTicket => "ZCode Relay 票据与目标设备不匹配。",
            Self::TicketExpired => "ZCode Relay 票据已过期。",
            Self::DeviceMismatch => "ZCode Relay 认证设备与目标不匹配。",
            Self::AuthenticationFailed => "ZCode Relay 认证失败。",
            Self::PairingRejected => "ZCode Relay 设备配对未完成。",
            Self::TerminalMismatch => "ZCode Relay 终端连接身份发生变化。",
            Self::Kicked => "ZCode Relay 终端已被替换。",
            Self::RemoteRejected => "ZCode Relay 拒绝了终端连接。",
            Self::InvalidFrame => "ZCode Relay 响应格式无效。",
            Self::Timeout => "ZCode Relay 连接超时。",
            Self::HeartbeatTimeout => "ZCode Relay 心跳超时。",
            Self::Disconnected => "ZCode Relay 连接已断开。",
            Self::TransportFailed => "ZCode Relay 连接失败。",
            Self::OwnerRejected => "ZCode Relay 所有权核验失败。",
        })
    }
}

impl std::error::Error for RelayError {}

pub struct RelayConnection {
    pub(crate) socket: RelaySocket,
    pub(crate) last_pair_ack: Instant,
    attempt: RelayAttempt,
    terminal_sid: String,
    buffered_payloads: Vec<Value>,
}

impl RelayConnection {
    pub fn terminal_sid(&self) -> &str {
        &self.terminal_sid
    }

    pub fn attempt(&self) -> &RelayAttempt {
        &self.attempt
    }

    pub fn into_parts(self) -> (RelaySocket, RelayAttempt, String) {
        (self.socket, self.attempt, self.terminal_sid)
    }

    pub(crate) fn take_buffered_payloads(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.buffered_payloads)
    }

    pub(crate) fn buffer_payload(&mut self, payload: Value) {
        self.buffered_payloads.push(payload);
    }
}

impl RelayConnector {
    pub fn new(timeout: Duration) -> Result<Self, RelayError> {
        let origin = Url::parse(OFFICIAL_RELAY_ORIGIN).map_err(|_| RelayError::TransportFailed)?;
        Self::with_origin(origin, timeout, PAIR_POLL_INTERVAL)
    }

    async fn connect_attempt(
        &self,
        ticket: &TerminalTicket,
        attempt: RelayAttempt,
    ) -> Result<RelayConnection, RelayError> {
        let now = Instant::now();
        if ticket.expires_at() <= now {
            return Err(RelayError::TicketExpired);
        }
        let deadline = std::cmp::min(now + self.timeout, ticket.expires_at());
        let request = self.request_url(ticket)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME_BYTES))
            .max_frame_size(Some(MAX_FRAME_BYTES));
        let connection = timeout_at(
            deadline.into(),
            connect_async_with_config(request.as_str(), Some(config), true),
        )
        .await
        .map_err(|_| RelayError::Timeout)?
        .map_err(|_| RelayError::TransportFailed)?;
        drop(request);
        let (mut socket, _) = connection;

        let auth = json!({
            "type": "auth_init",
            "device_sid": ticket.sid(),
            "meta": {
                "platform": "web",
                "version": "cmb-rust",
                "name": "Codex Mobile Bridge"
            }
        });
        let auth = serde_json::to_string(&auth).map_err(|_| RelayError::InvalidFrame)?;
        send_frame(&mut socket, Message::Text(auth.into()), deadline).await?;

        let handshake = self
            .await_pairing(&mut socket, ticket.sid(), deadline)
            .await;
        match handshake {
            Ok(terminal_sid) => Ok(RelayConnection {
                socket,
                last_pair_ack: Instant::now(),
                attempt,
                terminal_sid,
                buffered_payloads: Vec::new(),
            }),
            Err(error) => {
                let _ = timeout_at(deadline.into(), socket.close(None)).await;
                Err(error)
            }
        }
    }

    pub async fn connect(
        &self,
        ticket: TerminalTicket,
        link: &RemoteLink,
        local_mid: &str,
        owner_guard: &mut RelayOwnerGuard,
    ) -> Result<RelayConnection, RelayError> {
        if ticket.sid() != link.sid || ticket.mid() != link.mid || local_mid != link.mid {
            return Err(RelayError::InvalidTicket);
        }
        let attempt = owner_guard
            .begin_attempt(link, local_mid)
            .map_err(|_| RelayError::OwnerRejected)?;
        let epoch = attempt.epoch().clone();
        match self.connect_attempt(&ticket, attempt).await {
            Ok(connection) => Ok(connection),
            Err(error) => {
                let reason = match error {
                    RelayError::Kicked => RelayTermination::Kicked,
                    RelayError::Timeout
                    | RelayError::TicketExpired
                    | RelayError::HeartbeatTimeout => RelayTermination::TimedOut,
                    RelayError::Disconnected => RelayTermination::Disconnected,
                    _ => RelayTermination::HandshakeRejected,
                };
                owner_guard.terminate(&epoch, reason);
                Err(error)
            }
        }
    }

    async fn await_pairing(
        &self,
        socket: &mut RelaySocket,
        expected_sid: &str,
        deadline: Instant,
    ) -> Result<String, RelayError> {
        let mut terminal_sid = None;
        let mut authenticated = false;
        let mut last_ack = Instant::now();
        let mut next_query = Instant::now() + self.pair_poll_interval;

        loop {
            let next_deadline = std::cmp::min(deadline, next_query);
            tokio::select! {
                _ = sleep_until(next_deadline.into()) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(RelayError::Timeout);
                    }
                    if now.duration_since(last_ack) >= HEARTBEAT_TIMEOUT {
                        return Err(RelayError::HeartbeatTimeout);
                    }
                    if authenticated {
                        send_frame(
                            socket,
                            Message::Text(r#"{"type":"pair_status_query"}"#.into()),
                            deadline,
                        ).await?;
                    }
                    next_query = now + self.pair_poll_interval;
                }
                message = timeout_at(deadline.into(), socket.next()) => {
                    let message = message.map_err(|_| RelayError::Timeout)?;
                    let message = message.ok_or(RelayError::Disconnected)?
                        .map_err(|_| RelayError::TransportFailed)?;
                    match message {
                        Message::Text(text) => {
                            if text.len() > MAX_FRAME_BYTES {
                                return Err(RelayError::InvalidFrame);
                            }
                            let message: Value = serde_json::from_str(text.as_str())
                                .map_err(|_| RelayError::InvalidFrame)?;
                            match message.get("type").and_then(Value::as_str) {
                                Some("error") => return Err(relay_error(message.get("code").and_then(Value::as_str))),
                                Some("auth_ack") if !authenticated => {
                                    if message.get("device_sid").and_then(Value::as_str) != Some(expected_sid) {
                                        return Err(RelayError::DeviceMismatch);
                                    }
                                    let current_terminal = message.get("terminal_sid").and_then(Value::as_str)
                                        .filter(|value| valid_identifier(value))
                                        .ok_or(RelayError::InvalidFrame)?;
                                    let status = pair_status(message.get("pair_status"))?;
                                    authenticated = true;
                                    terminal_sid = Some(current_terminal.to_owned());
                                    last_ack = Instant::now();
                                    if status == PairStatus::Matched {
                                        return Ok(current_terminal.to_owned());
                                    }
                                    next_query = Instant::now() + self.pair_poll_interval;
                                }
                                Some("pair_status_ack") if authenticated => {
                                    let current_terminal = message.get("terminal_sid").and_then(Value::as_str)
                                        .ok_or(RelayError::TerminalMismatch)?;
                                    if terminal_sid.as_deref() != Some(current_terminal) {
                                        return Err(RelayError::TerminalMismatch);
                                    }
                                    let status = pair_status(message.get("pair_status"))?;
                                    last_ack = Instant::now();
                                    if status == PairStatus::Matched {
                                        return Ok(current_terminal.to_owned());
                                    }
                                    next_query = Instant::now() + self.pair_poll_interval;
                                }
                                _ => return Err(RelayError::InvalidFrame),
                            }
                        }
                        Message::Ping(payload) => {
                            send_frame(socket, Message::Pong(payload), deadline).await?;
                        }
                        Message::Close(_) => return Err(RelayError::Disconnected),
                        Message::Pong(_) => {}
                        Message::Binary(_) | Message::Frame(_) => return Err(RelayError::InvalidFrame),
                    }
                }
            }
        }
    }

    fn request_url(&self, ticket: &TerminalTicket) -> Result<Zeroizing<String>, RelayError> {
        let mut url = self.origin.clone();
        url.set_path(RELAY_PATH);
        url.query_pairs_mut()
            .append_pair("token", ticket.token_for_transport())
            .append_pair("mid", ticket.mid());
        let request = Zeroizing::new(url.to_string());
        url.set_query(None);
        Ok(request)
    }

    fn with_origin(
        origin: Url,
        timeout: Duration,
        pair_poll_interval: Duration,
    ) -> Result<Self, RelayError> {
        if timeout.is_zero() || timeout > MAX_TIMEOUT || pair_poll_interval.is_zero() {
            return Err(RelayError::InvalidTimeout);
        }
        Ok(Self {
            origin,
            timeout,
            pair_poll_interval,
        })
    }

    #[cfg(test)]
    pub(crate) fn for_loopback_test(origin: Url, timeout: Duration) -> Result<Self, RelayError> {
        let is_loopback = origin
            .host_str()
            .and_then(|host| host.parse::<IpAddr>().ok())
            .is_some_and(|address| address.is_loopback());
        if origin.scheme() != "ws" || !is_loopback {
            return Err(RelayError::TransportFailed);
        }
        Self::with_origin(origin, timeout, Duration::from_millis(10))
    }
}

async fn send_frame(
    socket: &mut RelaySocket,
    frame: Message,
    deadline: Instant,
) -> Result<(), RelayError> {
    timeout_at(deadline.into(), socket.send(frame))
        .await
        .map_err(|_| RelayError::Timeout)?
        .map_err(|_| RelayError::TransportFailed)
}

fn relay_error(code: Option<&str>) -> RelayError {
    match code {
        Some("KICKED") => RelayError::Kicked,
        Some("AUTH_FAILED") => RelayError::AuthenticationFailed,
        _ => RelayError::RemoteRejected,
    }
}

fn pair_status(value: Option<&Value>) -> Result<PairStatus, RelayError> {
    match value.and_then(Value::as_str) {
        Some("waiting") => Ok(PairStatus::Waiting),
        Some("matched") => Ok(PairStatus::Matched),
        Some(_) => Err(RelayError::PairingRejected),
        None => Err(RelayError::InvalidFrame),
    }
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.trim() == value
}

#[cfg(test)]
mod tests {
    use super::{RelayConnector, RelayError};
    use crate::http::TerminalTicket;
    use crate::{RelayOwnerGuard, RemoteLink, parse_link};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;
    use url::Url;

    const LINK: &str = "https://zcode.z.ai/remote/v4?sid=device-1&mid=machine-1";
    const TICKET: &str = "aaaaaaaaaaaaaaaaaaaaaA";

    #[derive(Clone, Copy)]
    enum ServerMode {
        Matched,
        WrongDevice,
        Kicked,
        Silent,
        WaitingThenMatched,
    }

    struct TestServer {
        origin: Url,
        accepted: Arc<AtomicUsize>,
        task: JoinHandle<()>,
    }

    async fn server(mode: ServerMode) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address: SocketAddr = listener.local_addr().unwrap();
        let origin = Url::parse(&format!("ws://{address}")).unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let server_accepted = Arc::clone(&accepted);
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            server_accepted.fetch_add(1, Ordering::SeqCst);
            let mut socket = accept_async(stream).await.unwrap();
            let request = socket.next().await.unwrap().unwrap();
            let Message::Text(request) = request else {
                panic!("expected auth_init text frame");
            };
            let request: serde_json::Value = serde_json::from_str(request.as_str()).unwrap();
            assert_eq!(
                request.get("type").and_then(serde_json::Value::as_str),
                Some("auth_init")
            );
            assert_eq!(
                request
                    .get("device_sid")
                    .and_then(serde_json::Value::as_str),
                Some("device-1")
            );

            match mode {
                ServerMode::Matched => {
                    socket
                        .send(Message::Text(
                            json!({"type":"auth_ack","device_sid":"device-1","terminal_sid":"terminal-1","pair_status":"matched"})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                }
                ServerMode::WrongDevice => {
                    socket
                        .send(Message::Text(
                            json!({"type":"auth_ack","device_sid":"another-device","terminal_sid":"terminal-1","pair_status":"matched"})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                }
                ServerMode::Kicked => {
                    socket
                        .send(Message::Text(
                            json!({"type":"error","code":"KICKED","message":"do not reveal this"})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                }
                ServerMode::Silent => {}
                ServerMode::WaitingThenMatched => {
                    socket
                        .send(Message::Text(
                            json!({"type":"auth_ack","device_sid":"device-1","terminal_sid":"terminal-1","pair_status":"waiting"})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                    let query = socket.next().await.unwrap().unwrap();
                    let Message::Text(query) = query else {
                        panic!("expected pair_status_query");
                    };
                    let query: serde_json::Value = serde_json::from_str(query.as_str()).unwrap();
                    assert_eq!(
                        query.get("type").and_then(serde_json::Value::as_str),
                        Some("pair_status_query")
                    );
                    socket
                        .send(Message::Text(
                            json!({"type":"pair_status_ack","terminal_sid":"terminal-1","pair_status":"matched"})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                }
            }
            let _ = tokio::time::timeout(Duration::from_millis(200), socket.next()).await;
        });
        TestServer {
            origin,
            accepted,
            task,
        }
    }

    fn link() -> RemoteLink {
        parse_link(LINK).unwrap()
    }

    fn ticket() -> TerminalTicket {
        TerminalTicket::synthetic(TICKET, "device-1", "machine-1", Duration::from_secs(60))
    }

    async fn connect(
        server: &TestServer,
        timeout: Duration,
    ) -> (Result<super::RelayConnection, RelayError>, RelayOwnerGuard) {
        let connector = RelayConnector::for_loopback_test(server.origin.clone(), timeout).unwrap();
        let mut owner_guard = RelayOwnerGuard::default();
        let result = connector
            .connect(ticket(), &link(), "machine-1", &mut owner_guard)
            .await;
        (result, owner_guard)
    }

    #[tokio::test]
    async fn authenticates_and_waits_for_exact_matched_pair_status() {
        for mode in [ServerMode::Matched, ServerMode::WaitingThenMatched] {
            let server = server(mode).await;
            let (result, owner_guard) = connect(&server, Duration::from_secs(1)).await;
            let connection = result.unwrap();
            assert_eq!(connection.terminal_sid(), "terminal-1");
            assert_eq!(connection.attempt().epoch().value(), 1);
            assert!(owner_guard.current_owner().is_none());
            assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
            drop(connection);
            server.task.await.unwrap();
        }
    }

    #[tokio::test]
    async fn rejects_relay_authentication_for_another_device_and_clears_attempt() {
        let server = server(ServerMode::WrongDevice).await;
        let (result, owner_guard) = connect(&server, Duration::from_secs(1)).await;

        assert_eq!(take_error(result), RelayError::DeviceMismatch);
        assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
        assert!(owner_guard.current_owner().is_none());
        assert!(owner_guard.last_termination().is_some());
        server.task.await.unwrap();
    }

    #[tokio::test]
    async fn kicked_terminates_without_reconnect_or_ticket_replay() {
        let server = server(ServerMode::Kicked).await;
        let (result, owner_guard) = connect(&server, Duration::from_secs(1)).await;

        assert_eq!(take_error(result), RelayError::Kicked);
        assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
        assert!(owner_guard.current_owner().is_none());
        assert_eq!(
            owner_guard.last_termination().map(|(_, reason)| reason),
            Some(crate::RelayTermination::Kicked)
        );
        server.task.await.unwrap();
    }

    #[tokio::test]
    async fn silent_relay_times_out_and_does_not_reconnect() {
        let server = server(ServerMode::Silent).await;
        let (result, owner_guard) = connect(&server, Duration::from_millis(50)).await;

        assert_eq!(take_error(result), RelayError::Timeout);
        assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
        assert!(owner_guard.current_owner().is_none());
        server.task.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_ticket_or_local_owner_mismatch_before_connecting() {
        let server = server(ServerMode::Silent).await;
        let connector =
            RelayConnector::for_loopback_test(server.origin.clone(), Duration::from_secs(1))
                .unwrap();
        let mut owner_guard = RelayOwnerGuard::default();
        let mismatched =
            TerminalTicket::synthetic(TICKET, "device-1", "another-mid", Duration::from_secs(60));

        assert_eq!(
            take_error(
                connector
                    .connect(mismatched, &link(), "machine-1", &mut owner_guard)
                    .await,
            ),
            RelayError::InvalidTicket
        );
        assert_eq!(
            take_error(
                connector
                    .connect(ticket(), &link(), "another-mid", &mut owner_guard)
                    .await,
            ),
            RelayError::InvalidTicket
        );
        assert_eq!(server.accepted.load(Ordering::SeqCst), 0);
    }

    fn take_error<T>(result: Result<T, RelayError>) -> RelayError {
        match result {
            Err(error) => error,
            Ok(_) => panic!("expected a redacted relay error"),
        }
    }
}
