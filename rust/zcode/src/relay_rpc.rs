use crate::relay_frames::{
    AckFrameAssembler, FrameOutcome, MAX_LOGICAL_MESSAGE_BYTES, MAX_PHYSICAL_FRAME_BYTES, RelayAck,
    RelayFrame, RelayFrameEncoder, RelayIdentity,
};
use crate::rpc_codec::{MAX_SAFE_REQUEST_ID, RpcValue, decode_channel_response, encode_request};
use crate::{RelayAttempt, RelayConnection, RelaySocket};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio::time::{sleep_until, timeout_at};
use tokio_tungstenite::tungstenite::Message;

const MAX_TIMEOUT: Duration = Duration::from_secs(180);
const PAIR_POLL_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BUFFERED_BYTES: usize = 2 * MAX_PHYSICAL_FRAME_BYTES;
const CHANNEL_INITIALIZE_BYTES: &[u8] = &[4, 1, 6, 200, 1, 0];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelayRpcError {
    InvalidTimeout,
    InvalidIdentity,
    UnsupportedCall,
    RequestTooLarge,
    RequestRejected,
    SequenceExhausted,
    InvalidFrame,
    InvalidAck,
    InvalidResponse,
    UnexpectedResponse,
    PairingLost,
    TerminalMismatch,
    Kicked,
    RemoteRejected,
    SessionNotResident,
    Timeout,
    HeartbeatTimeout,
    Disconnected,
    TransportFailed,
    Terminal,
}

impl fmt::Display for RelayRpcError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "ZCode RPC 超时配置无效。",
            Self::InvalidIdentity => "ZCode RPC 工作区连接身份无效。",
            Self::UnsupportedCall => "ZCode RPC 不支持此操作。",
            Self::RequestTooLarge => "ZCode RPC 请求超出大小限制。",
            Self::RequestRejected => "ZCode RPC 请求格式无效。",
            Self::SequenceExhausted => "ZCode RPC 请求序号已耗尽。",
            Self::InvalidFrame => "ZCode RPC 传输帧无效。",
            Self::InvalidAck => "ZCode RPC 确认帧无效。",
            Self::InvalidResponse => "ZCode RPC 响应格式无效。",
            Self::UnexpectedResponse => "ZCode RPC 响应与当前请求不匹配。",
            Self::PairingLost => "ZCode RPC 设备配对已失效。",
            Self::TerminalMismatch => "ZCode RPC 终端身份发生变化。",
            Self::Kicked => "ZCode RPC 终端已被替换。",
            Self::RemoteRejected => "ZCode RPC 远端拒绝了请求。",
            Self::SessionNotResident => "此聊天尚未在 ZCode 中打开，请在原应用中打开后再读取。",
            Self::Timeout => "ZCode RPC 请求超时。",
            Self::HeartbeatTimeout => "ZCode RPC 心跳超时。",
            Self::Disconnected => "ZCode RPC 连接已断开。",
            Self::TransportFailed => "ZCode RPC 传输失败。",
            Self::Terminal => "ZCode RPC 连接已终止，请显式重新连接。",
        })
    }
}

impl std::error::Error for RelayRpcError {}

pub struct RelayRpcSession {
    socket: Option<RelaySocket>,
    attempt: Option<RelayAttempt>,
    terminal_sid: String,
    identity: RelayIdentity,
    encoder: RelayFrameEncoder,
    assembler: AckFrameAssembler,
    buffered_payloads: VecDeque<Value>,
    timeout: Duration,
    pair_poll_interval: Duration,
    last_pair_ack: Instant,
    last_query: Instant,
    initialized: bool,
    next_request_id: u64,
    last_sent_message_seq: u64,
    last_acked_message_seq: u64,
    terminal_reason: Option<RelayRpcError>,
}

enum Input {
    Query,
    Buffered(Value),
    Frame(Message),
}

impl RelayRpcSession {
    pub fn connect(
        mut connection: RelayConnection,
        identity: RelayIdentity,
        timeout: Duration,
    ) -> Result<Self, RelayRpcError> {
        let buffered_payloads = connection.take_buffered_payloads();
        let last_pair_ack = connection.last_pair_ack;
        let (socket, attempt, terminal_sid) = connection.into_parts();
        Self::from_parts(
            socket,
            attempt,
            terminal_sid,
            identity,
            timeout,
            buffered_payloads,
            last_pair_ack,
        )
    }

    fn from_parts(
        socket: RelaySocket,
        attempt: RelayAttempt,
        terminal_sid: String,
        identity: RelayIdentity,
        timeout: Duration,
        buffered_payloads: Vec<Value>,
        last_pair_ack: Instant,
    ) -> Result<Self, RelayRpcError> {
        if timeout.is_zero() || timeout > MAX_TIMEOUT {
            return Err(RelayRpcError::InvalidTimeout);
        }
        if terminal_sid.is_empty()
            || terminal_sid.len() > 128
            || terminal_sid.trim() != terminal_sid
        {
            return Err(RelayRpcError::InvalidIdentity);
        }
        let encoder =
            RelayFrameEncoder::new(identity.clone()).map_err(|_| RelayRpcError::InvalidIdentity)?;
        let assembler =
            AckFrameAssembler::new(identity.clone()).map_err(|_| RelayRpcError::InvalidIdentity)?;
        let buffered_bytes = buffered_payloads
            .iter()
            .try_fold(0usize, |total, payload| {
                let size = serde_json::to_vec(payload)
                    .map_err(|_| RelayRpcError::InvalidFrame)?
                    .len();
                if size > MAX_PHYSICAL_FRAME_BYTES {
                    return Err(RelayRpcError::InvalidFrame);
                }
                total
                    .checked_add(size)
                    .filter(|total| *total <= MAX_BUFFERED_BYTES)
                    .ok_or(RelayRpcError::InvalidFrame)
            })?;
        if buffered_bytes > MAX_BUFFERED_BYTES {
            return Err(RelayRpcError::InvalidFrame);
        }
        Ok(Self {
            socket: Some(socket),
            attempt: Some(attempt),
            terminal_sid,
            identity,
            encoder,
            assembler,
            buffered_payloads: buffered_payloads.into(),
            timeout,
            pair_poll_interval: PAIR_POLL_INTERVAL,
            last_pair_ack,
            last_query: last_pair_ack,
            initialized: false,
            next_request_id: 0,
            last_sent_message_seq: 0,
            last_acked_message_seq: 0,
            terminal_reason: None,
        })
    }

    pub fn terminal_sid(&self) -> &str {
        &self.terminal_sid
    }

    pub fn attempt(&self) -> Option<&RelayAttempt> {
        self.attempt.as_ref()
    }

    pub fn take_attempt(&mut self) -> Option<RelayAttempt> {
        self.attempt.take()
    }

    pub fn terminal_reason(&self) -> Option<RelayRpcError> {
        self.terminal_reason
    }

    pub(crate) fn terminate(&mut self) {
        self.terminal_reason = Some(RelayRpcError::Terminal);
        self.buffered_payloads.clear();
        self.socket = None;
        self.attempt = None;
    }

    pub(crate) async fn call(
        &mut self,
        channel: &str,
        method: &str,
        args: &[RpcValue],
    ) -> Result<RpcValue, RelayRpcError> {
        if self.terminal_reason.is_some() {
            return Err(RelayRpcError::Terminal);
        }
        if !allowed_call(channel, method, args) {
            return Err(RelayRpcError::UnsupportedCall);
        }
        let request_id = self.next_request_id;
        if request_id > MAX_SAFE_REQUEST_ID {
            return Err(RelayRpcError::SequenceExhausted);
        }
        let request = encode_request(request_id, channel, method, args)
            .map_err(|_| RelayRpcError::RequestRejected)?;
        if request.len() > MAX_LOGICAL_MESSAGE_BYTES {
            return Err(RelayRpcError::RequestTooLarge);
        }
        self.next_request_id = request_id + 1;
        let result = self.exchange(request_id, &request).await;
        if method == "conversationRowsRangeV4"
            && matches!(result, Err(RelayRpcError::SessionNotResident))
        {
            return result;
        }
        if let Err(error) = result {
            self.terminal_reason = Some(error);
            self.buffered_payloads.clear();
            self.socket = None;
            self.attempt = None;
        }
        result
    }

    async fn exchange(
        &mut self,
        request_id: u64,
        request: &[u8],
    ) -> Result<RpcValue, RelayRpcError> {
        let deadline = Instant::now() + self.timeout;

        while !self.initialized {
            let payload = self.next_payload(deadline).await?;
            if self
                .accept_payload(payload, None, deadline)
                .await?
                .is_some()
            {
                return Err(RelayRpcError::UnexpectedResponse);
            }
        }

        let frames = self
            .encoder
            .encode(request)
            .map_err(|_| RelayRpcError::InvalidFrame)?;
        for frame in frames {
            self.last_sent_message_seq = frame.message_seq;
            self.send_payload(&frame, deadline).await?;
        }

        loop {
            let payload = self.next_payload(deadline).await?;
            if let Some(value) = self
                .accept_payload(payload, Some(request_id), deadline)
                .await?
            {
                return Ok(value);
            }
        }
    }

    async fn accept_payload(
        &mut self,
        payload: Value,
        request_id: Option<u64>,
        deadline: Instant,
    ) -> Result<Option<RpcValue>, RelayRpcError> {
        match payload.get("zcode_type").and_then(Value::as_str) {
            Some("rpc-frame-ack") => {
                let ack: RelayAck =
                    serde_json::from_value(payload).map_err(|_| RelayRpcError::InvalidAck)?;
                if ack.bridge_session_id != self.identity.bridge_session_id
                    || ack.bridge_generation != self.identity.bridge_generation
                    || ack.recovery_id != self.identity.recovery_id
                    || ack.ack_message_seq == 0
                    || ack.ack_message_seq > self.last_sent_message_seq
                    || ack.ack_message_seq < self.last_acked_message_seq
                {
                    return Err(RelayRpcError::InvalidAck);
                }
                self.last_acked_message_seq = ack.ack_message_seq;
                Ok(None)
            }
            Some("rpc-frame") => {
                let frame: RelayFrame =
                    serde_json::from_value(payload).map_err(|_| RelayRpcError::InvalidFrame)?;
                let outcome = self
                    .assembler
                    .accept(frame)
                    .map_err(|_| RelayRpcError::InvalidFrame)?;
                let bytes = match outcome {
                    FrameOutcome::Incomplete => return Ok(None),
                    FrameOutcome::Duplicate { ack } => {
                        if let Some(ack) = ack {
                            self.send_payload(&ack, deadline).await?;
                        }
                        return Ok(None);
                    }
                    FrameOutcome::Complete { bytes, ack } => {
                        self.send_payload(&ack, deadline).await?;
                        bytes
                    }
                };
                if bytes == CHANNEL_INITIALIZE_BYTES {
                    if self.initialized || request_id.is_some() {
                        return Err(RelayRpcError::InvalidResponse);
                    }
                    self.initialized = true;
                    return Ok(None);
                }
                if !self.initialized {
                    return Err(RelayRpcError::InvalidResponse);
                }
                let (kind, response) =
                    decode_channel_response(&bytes).map_err(|_| RelayRpcError::InvalidResponse)?;
                if Some(response.id) != request_id {
                    return Err(RelayRpcError::UnexpectedResponse);
                }
                if kind == 202 {
                    if let RpcValue::Object(fields) = response.value
                        && fields.iter().any(|(key, value)| {
                            key == "message"
                                && matches!(value, RpcValue::String(message)
                                if message.ends_with(" (proto.sessionNotResident)"))
                        })
                    {
                        return Err(RelayRpcError::SessionNotResident);
                    }
                    return Err(RelayRpcError::RemoteRejected);
                }
                Ok(Some(response.value))
            }
            _ => Err(RelayRpcError::InvalidFrame),
        }
    }

    fn heartbeat_deadline(&self) -> Instant {
        self.last_pair_ack + HEARTBEAT_TIMEOUT
    }

    // Only the wait may be cancelled by an incoming command. Complete every
    // frame (including its ACK) before starting a new RPC on this socket.
    async fn next_input(&mut self) -> Result<Input, RelayRpcError> {
        let now = Instant::now();
        let expiry = self.heartbeat_deadline();
        if now >= expiry {
            return Err(RelayRpcError::HeartbeatTimeout);
        }
        self.assembler
            .expire()
            .map_err(|_| RelayRpcError::InvalidFrame)?;
        let next_query = self.last_query + self.pair_poll_interval;
        if now >= next_query {
            return Ok(Input::Query);
        }
        if let Some(payload) = self.buffered_payloads.pop_front() {
            return Ok(Input::Buffered(payload));
        }
        let socket = self.socket.as_mut().ok_or(RelayRpcError::Terminal)?;
        let input = tokio::select! {
            _ = sleep_until(next_query.min(expiry).into()) => Input::Query,
            message = socket.next() => Input::Frame(message.ok_or(RelayRpcError::Disconnected)?
                .map_err(|_| RelayRpcError::TransportFailed)?),
        };
        if Instant::now() >= expiry {
            return Err(RelayRpcError::HeartbeatTimeout);
        }
        Ok(input)
    }

    async fn handle_input(
        &mut self,
        input: Input,
        deadline: Instant,
    ) -> Result<Option<Value>, RelayRpcError> {
        match input {
            Input::Query => {
                self.send_json(
                    &json!({"type":"pair_status_query","client_ts":unix_seconds()?}),
                    deadline,
                )
                .await?;
                self.last_query = Instant::now();
            }
            Input::Buffered(payload) => return Ok(Some(payload)),
            Input::Frame(Message::Text(text)) => {
                if text.len() > MAX_PHYSICAL_FRAME_BYTES {
                    return Err(RelayRpcError::InvalidFrame);
                }
                let mut message: Value =
                    serde_json::from_str(text.as_str()).map_err(|_| RelayRpcError::InvalidFrame)?;
                match message.get("type").and_then(Value::as_str) {
                    Some("data") => {
                        let payload = message
                            .get_mut("payload")
                            .ok_or(RelayRpcError::InvalidFrame)?;
                        return Ok(Some(payload.take()));
                    }
                    Some("pair_status_ack") => {
                        if message.get("terminal_sid").and_then(Value::as_str)
                            != Some(&self.terminal_sid)
                        {
                            return Err(RelayRpcError::TerminalMismatch);
                        }
                        if message.get("pair_status").and_then(Value::as_str) != Some("matched") {
                            return Err(RelayRpcError::PairingLost);
                        }
                        self.last_pair_ack = Instant::now();
                    }
                    Some("error")
                        if message.get("code").and_then(Value::as_str) == Some("KICKED") =>
                    {
                        return Err(RelayRpcError::Kicked);
                    }
                    Some("error") => return Err(RelayRpcError::RemoteRejected),
                    _ => return Err(RelayRpcError::InvalidFrame),
                }
            }
            Input::Frame(Message::Ping(payload)) => {
                let socket = self.socket.as_mut().ok_or(RelayRpcError::Terminal)?;
                timeout_at(deadline.into(), socket.send(Message::Pong(payload)))
                    .await
                    .map_err(|_| RelayRpcError::Timeout)?
                    .map_err(|_| RelayRpcError::TransportFailed)?;
            }
            Input::Frame(Message::Pong(_)) => {}
            Input::Frame(Message::Close(_)) => return Err(RelayRpcError::Disconnected),
            Input::Frame(_) => return Err(RelayRpcError::InvalidFrame),
        }
        Ok(None)
    }

    async fn next_payload(&mut self, deadline: Instant) -> Result<Value, RelayRpcError> {
        loop {
            if Instant::now() >= deadline {
                return Err(RelayRpcError::Timeout);
            }
            let input = timeout_at(deadline.into(), self.next_input())
                .await
                .map_err(|_| RelayRpcError::Timeout)??;
            if let Some(payload) = self
                .handle_input(input, deadline.min(self.heartbeat_deadline()))
                .await?
            {
                return Ok(payload);
            }
        }
    }

    pub(crate) async fn wait_for_read<T>(
        &mut self,
        reads: &mut mpsc::Receiver<T>,
    ) -> Result<T, RelayRpcError> {
        loop {
            let input = tokio::select! {
                input = self.next_input() => input?,
                read = reads.recv() => return read.ok_or(RelayRpcError::Disconnected),
            };
            let deadline = self.heartbeat_deadline();
            if let Some(payload) = self.handle_input(input, deadline).await? {
                self.accept_payload(payload, None, deadline).await?;
            }
        }
    }

    async fn send_payload<T: Serialize>(
        &mut self,
        payload: &T,
        deadline: Instant,
    ) -> Result<(), RelayRpcError> {
        self.send_json(
            &json!({"type":"data","payload":payload,"client_ts":unix_seconds()?}),
            deadline,
        )
        .await
    }

    async fn send_json<T: Serialize>(
        &mut self,
        value: &T,
        deadline: Instant,
    ) -> Result<(), RelayRpcError> {
        let expiry = self.heartbeat_deadline();
        if Instant::now() >= expiry {
            return Err(RelayRpcError::HeartbeatTimeout);
        }
        let text = serde_json::to_string(value).map_err(|_| RelayRpcError::InvalidFrame)?;
        if text.len() > MAX_PHYSICAL_FRAME_BYTES {
            return Err(RelayRpcError::InvalidFrame);
        }
        let socket = self.socket.as_mut().ok_or(RelayRpcError::Terminal)?;
        timeout_at(
            deadline.min(expiry).into(),
            socket.send(Message::Text(text.into())),
        )
        .await
        .map_err(|_| RelayRpcError::Timeout)?
        .map_err(|_| RelayRpcError::TransportFailed)
    }
}

fn allowed_call(channel: &str, method: &str, args: &[RpcValue]) -> bool {
    match (channel, method, args) {
        ("zcode-agent", "helloConversationV4", [])
        | ("zcode-agent", "initializeConversationV4", [RpcValue::Object(_)])
        | ("project", "readTree", []) => true,
        ("zcode-agent", "conversationRowsRangeV4", [RpcValue::Object(fields)]) => {
            let mut modes = fields.iter().filter(|(key, _)| key == "residency");
            matches!(modes.next(), Some((_, RpcValue::String(value))) if value == "resident-only")
                && modes.next().is_none()
        }
        _ => false,
    }
}

fn unix_seconds() -> Result<u64, RelayRpcError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| RelayRpcError::TransportFailed)
}

#[cfg(test)]
mod tests {
    use super::{CHANNEL_INITIALIZE_BYTES, RelayRpcError, RelayRpcSession};
    use crate::relay_frames::{
        AckFrameAssembler, FrameOutcome, RelayAck, RelayFrame, RelayFrameEncoder, RelayIdentity,
    };
    use crate::rpc_codec::{RpcValue, decode_request, encode_request, encode_response};
    use crate::{RelayOwnerGuard, parse_link};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::{WebSocketStream, accept_async, connect_async};

    const LINK: &str = "https://zcode.z.ai/remote/v4?sid=device-1&mid=machine-1";
    const HELLO_REQUEST_HEX: &str =
        "040406640600010b7a636f64652d6167656e74011368656c6c6f436f6e766572736174696f6e56340400";

    #[derive(Clone, Copy)]
    enum Mode {
        Reply,
        LargeReply,
        WrongResponseId,
        InvalidAck,
        Silent,
        Kicked,
        Close,
        NoFrames,
        PairPoll,
    }

    struct Server {
        session: RelayRpcSession,
        requests: Arc<AtomicUsize>,
        acknowledgments: Arc<AtomicUsize>,
        task: JoinHandle<()>,
    }

    fn identity() -> RelayIdentity {
        RelayIdentity {
            bridge_session_id: "bridge-session".into(),
            bridge_generation: Some(3),
            recovery_id: Some("recovery-id".into()),
        }
    }

    async fn fixture(mode: Mode) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let acknowledgments = Arc::new(AtomicUsize::new(0));
        let server_requests = Arc::clone(&requests);
        let server_acks = Arc::clone(&acknowledgments);
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            if matches!(mode, Mode::NoFrames) {
                let incoming =
                    tokio::time::timeout(Duration::from_millis(100), socket.next()).await;
                if let Ok(Some(Ok(Message::Text(_)))) = incoming {
                    server_requests.fetch_add(1, Ordering::SeqCst);
                }
                return;
            }

            let mut encoder = RelayFrameEncoder::new(identity()).unwrap();
            let mut assembler = AckFrameAssembler::new(identity()).unwrap();
            for frame in encoder.encode(CHANNEL_INITIALIZE_BYTES).unwrap() {
                send_payload(&mut socket, &frame).await;
            }
            let request = loop {
                let Some(message) = socket.next().await else {
                    return;
                };
                let Ok(Message::Text(text)) = message else {
                    return;
                };
                let message: Value = serde_json::from_str(text.as_str()).unwrap();
                let payload = message.get("payload").unwrap();
                match payload.get("zcode_type").and_then(Value::as_str) {
                    Some("rpc-frame-ack") => {
                        let ack: RelayAck = serde_json::from_value(payload.clone()).unwrap();
                        assert_eq!(ack.ack_message_seq, 1);
                        server_acks.fetch_add(1, Ordering::SeqCst);
                    }
                    Some("rpc-frame") => {
                        assert_eq!(server_acks.load(Ordering::SeqCst), 1);
                        let frame: RelayFrame = serde_json::from_value(payload.clone()).unwrap();
                        if let FrameOutcome::Complete { bytes, ack } =
                            assembler.accept(frame).unwrap()
                        {
                            let request = decode_request(&bytes).unwrap();
                            assert_eq!(request.id, 0);
                            if request.method == "helloConversationV4" {
                                assert_eq!(bytes, hex_bytes(HELLO_REQUEST_HEX));
                            }
                            server_requests.fetch_add(1, Ordering::SeqCst);
                            send_payload(&mut socket, &ack).await;
                            break request;
                        }
                    }
                    _ => panic!("expected RPC frame or ack"),
                }
            };

            match mode {
                Mode::Silent => {}
                Mode::Kicked => {
                    socket
                        .send(Message::Text(
                            json!({"type":"error","code":"KICKED","message":"private-error-body"})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                }
                Mode::Close => {
                    socket.close(None).await.unwrap();
                    return;
                }
                Mode::InvalidAck => {
                    let ack = RelayAck {
                        zcode_type: "rpc-frame-ack".into(),
                        bridge_session_id: identity().bridge_session_id,
                        bridge_generation: identity().bridge_generation,
                        recovery_id: identity().recovery_id,
                        ack_message_seq: 2,
                    };
                    send_payload(&mut socket, &ack).await;
                }
                Mode::Reply | Mode::LargeReply | Mode::WrongResponseId | Mode::PairPoll => {
                    if matches!(mode, Mode::PairPoll) {
                        let Message::Text(query) = socket.next().await.unwrap().unwrap() else {
                            panic!("expected pair query");
                        };
                        let query: Value = serde_json::from_str(query.as_str()).unwrap();
                        assert_eq!(query["type"], "pair_status_query");
                        socket
                            .send(Message::Text(json!({"type":"pair_status_ack","terminal_sid":"terminal-session","pair_status":"matched"}).to_string().into()))
                            .await
                            .unwrap();
                    }
                    let value = RpcValue::String(if matches!(mode, Mode::LargeReply) {
                        "x".repeat(1_400_000)
                    } else {
                        "read-only-result".into()
                    });
                    let response_id = if matches!(mode, Mode::WrongResponseId) {
                        request.id + 1
                    } else {
                        request.id
                    };
                    let bytes = encode_response(response_id, &value).unwrap();
                    for frame in encoder.encode(&bytes).unwrap() {
                        send_payload(&mut socket, &frame).await;
                    }
                }
                Mode::NoFrames => unreachable!(),
            }

            loop {
                // A multi-frame response can take longer than 300 ms to decode in debug builds.
                // Let the client finish the exchange or close the socket within the RPC deadline.
                let incoming = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
                let Ok(Some(Ok(Message::Text(text)))) = incoming else {
                    break;
                };
                let message: Value = serde_json::from_str(text.as_str()).unwrap();
                if let Some(payload) = message.get("payload") {
                    if payload.get("zcode_type").and_then(Value::as_str) == Some("rpc-frame-ack") {
                        let ack: RelayAck = serde_json::from_value(payload.clone()).unwrap();
                        assert_eq!(ack.ack_message_seq, 2);
                        server_acks.fetch_add(1, Ordering::SeqCst);
                    } else {
                        server_requests.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        });
        let (socket, _) = connect_async(format!("ws://{address}")).await.unwrap();
        let link = parse_link(LINK).unwrap();
        let attempt = RelayOwnerGuard::default()
            .begin_attempt(&link, "machine-1")
            .unwrap();
        let session = RelayRpcSession::from_parts(
            socket,
            attempt,
            "terminal-session".into(),
            identity(),
            Duration::from_secs(5),
            vec![],
            Instant::now(),
        )
        .unwrap();
        Server {
            session,
            requests,
            acknowledgments,
            task,
        }
    }

    async fn send_payload<T: serde::Serialize>(
        socket: &mut WebSocketStream<TcpStream>,
        payload: &T,
    ) {
        socket
            .send(Message::Text(
                json!({"type":"data","payload":payload,"client_ts":1})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
    }

    fn hex_bytes(value: &str) -> Vec<u8> {
        let (pairs, remainder) = value.as_bytes().as_chunks::<2>();
        assert!(remainder.is_empty());
        pairs
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn uses_real_codec_vector_and_acknowledges_channel_initialize_before_request() {
        let mut server = fixture(Mode::Reply).await;
        assert_eq!(
            server
                .session
                .call("zcode-agent", "helloConversationV4", &[])
                .await
                .unwrap(),
            RpcValue::String("read-only-result".into())
        );
        assert!(server.session.terminal_reason().is_none());
        drop(server.session);
        server.task.await.unwrap();
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        assert_eq!(server.acknowledgments.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn reassembles_large_reply_without_acknowledging_incomplete_fragments() {
        let mut server = fixture(Mode::LargeReply).await;
        let result = server
            .session
            .call("project", "readTree", &[])
            .await
            .unwrap();
        let RpcValue::String(value) = result else {
            panic!("expected the synthetic large string");
        };
        assert_eq!(value.len(), 1_400_000);
        drop(server.session);
        server.task.await.unwrap();
        assert_eq!(server.acknowledgments.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn mismatched_rpc_id_is_terminal_and_cannot_complete_or_retry_current_call() {
        let mut server = fixture(Mode::WrongResponseId).await;
        assert_eq!(
            server
                .session
                .call("zcode-agent", "helloConversationV4", &[])
                .await,
            Err(RelayRpcError::UnexpectedResponse)
        );
        assert_eq!(
            server
                .session
                .call("zcode-agent", "helloConversationV4", &[])
                .await,
            Err(RelayRpcError::Terminal)
        );
        server.task.await.unwrap();
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn timeout_kicked_bad_ack_and_close_are_terminal_without_automatic_replay() {
        for (mode, expected) in [
            (Mode::Silent, RelayRpcError::Timeout),
            (Mode::Kicked, RelayRpcError::Kicked),
            (Mode::InvalidAck, RelayRpcError::InvalidAck),
            (Mode::Close, RelayRpcError::Disconnected),
        ] {
            let mut server = fixture(mode).await;
            server.session.timeout = if matches!(mode, Mode::Silent) {
                Duration::from_millis(50)
            } else {
                Duration::from_secs(1)
            };
            let error = server
                .session
                .call("zcode-agent", "helloConversationV4", &[])
                .await
                .unwrap_err();
            assert_eq!(error, expected);
            assert!(!format!("{error:?} {error}").contains("private-error-body"));
            assert_eq!(
                server.session.call("project", "readTree", &[]).await,
                Err(RelayRpcError::Terminal)
            );
            server.task.await.unwrap();
            assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn writes_and_subscriptions_are_denied_before_any_socket_send() {
        let mut server = fixture(Mode::NoFrames).await;
        for (channel, method) in [
            ("zcode-agent", "sendConversationCommandV4"),
            ("zcode-agent", "subscribeConversationV4"),
            ("zcode-agent", "attachmentCommitV4"),
            ("project", "prepareSession"),
            ("zcode-task", "renameTask"),
            ("zcode-agent", "stop"),
            ("zcode-agent", "getSessionLifecycle"),
            ("zcode-agent", "conversationRowsRangeV4"),
        ] {
            assert_eq!(
                server.session.call(channel, method, &[]).await,
                Err(RelayRpcError::UnsupportedCall)
            );
        }
        assert!(server.session.terminal_reason().is_none());
        drop(server.session);
        server.task.await.unwrap();
        assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn starting_a_new_rpc_does_not_extend_an_expired_pairing() {
        let mut server = fixture(Mode::NoFrames).await;
        server.session.initialized = true;
        server.session.last_pair_ack = Instant::now() - super::HEARTBEAT_TIMEOUT;
        assert_eq!(
            server.session.call("project", "readTree", &[]).await,
            Err(RelayRpcError::HeartbeatTimeout)
        );
        assert_eq!(
            server.session.terminal_reason(),
            Some(RelayRpcError::HeartbeatTimeout)
        );
        server.task.await.unwrap();
        assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn keeps_the_paired_terminal_alive_while_a_call_waits() {
        let mut server = fixture(Mode::PairPoll).await;
        server.session.pair_poll_interval = Duration::from_millis(10);
        let started = Instant::now();
        assert_eq!(
            server
                .session
                .call("zcode-agent", "helloConversationV4", &[])
                .await
                .unwrap(),
            RpcValue::String("read-only-result".into())
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        drop(server.session);
        server.task.await.unwrap();
    }

    #[test]
    fn hello_request_vector_is_not_a_generic_write_envelope() {
        assert_eq!(
            encode_request(0, "zcode-agent", "helloConversationV4", &[]).unwrap(),
            hex_bytes(HELLO_REQUEST_HEX)
        );
    }
}
