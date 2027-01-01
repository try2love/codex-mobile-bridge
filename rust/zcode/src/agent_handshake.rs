use crate::bootstrap::BootstrappedRelay;
use crate::remote_history::RemoteHistoryReader;
use crate::rpc_codec::RpcValue;
use crate::{
    PairStatus, RelayEpoch, RelayHandshakeEvidence, RelayOwnerError, RelayOwnerGuard,
    RelayRpcError, RelayRpcSession, RemoteLink, VerifiedRelayOwner,
};
use std::fmt;
use std::time::Duration;

const PROTOCOL_VERSION: i32 = 3;
const CLIENT_MODE: &str = "web-remote-replayable";
const DELIVERY_PROFILE: &str = "replayable";
const MAX_ID_BYTES: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentV4Hello {
    protocol_version: i32,
    connection_id: String,
}

impl AgentV4Hello {
    pub fn protocol_version(&self) -> i32 {
        self.protocol_version
    }

    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }
}

pub struct VerifiedAgentRelay {
    pub(crate) rpc: RelayRpcSession,
    pub(crate) history: RemoteHistoryReader,
    hello: AgentV4Hello,
    owner: VerifiedRelayOwner,
}

impl VerifiedAgentRelay {
    pub fn hello(&self) -> &AgentV4Hello {
        &self.hello
    }

    pub fn owner(&self) -> &VerifiedRelayOwner {
        &self.owner
    }

    pub fn terminal_reason(&self) -> Option<RelayRpcError> {
        self.rpc.terminal_reason()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentHandshakeError {
    InvalidTimeout,
    InvalidClientId,
    StaleOwner,
    InvalidHello,
    InitializeRejected,
    Owner(RelayOwnerError),
    Rpc(RelayRpcError),
}

impl fmt::Display for AgentHandshakeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "ZCode Agent V4 握手超时配置无效。",
            Self::InvalidClientId => "ZCode Agent V4 客户端身份无效。",
            Self::StaleOwner => "ZCode Agent V4 Relay owner 已失效。",
            Self::InvalidHello => "ZCode Agent V4 hello 响应不兼容。",
            Self::InitializeRejected => "ZCode Agent V4 初始化被拒绝。",
            Self::Owner(_) => "ZCode Agent V4 owner 身份核验失败。",
            Self::Rpc(_) => "ZCode Agent V4 RPC 握手失败。",
        })
    }
}

impl std::error::Error for AgentHandshakeError {}

impl From<RelayRpcError> for AgentHandshakeError {
    fn from(error: RelayRpcError) -> Self {
        Self::Rpc(error)
    }
}

impl From<RelayOwnerError> for AgentHandshakeError {
    fn from(error: RelayOwnerError) -> Self {
        Self::Owner(error)
    }
}

impl VerifiedAgentRelay {
    pub async fn connect(
        bootstrapped: BootstrappedRelay,
        link: &RemoteLink,
        local_mid: &str,
        owner_guard: &mut RelayOwnerGuard,
        client_id: &str,
        timeout: Duration,
    ) -> Result<Self, AgentHandshakeError> {
        if timeout.is_zero() || timeout > Duration::from_secs(180) {
            return Err(AgentHandshakeError::InvalidTimeout);
        }
        let (connection, identity, window_control_session_id, workspace) =
            bootstrapped.into_parts();
        let epoch = connection.attempt().epoch().clone();
        if !owner_guard.is_pending(connection.attempt()) {
            return Err(AgentHandshakeError::StaleOwner);
        }
        if !valid_id(client_id) || link.require_local_mid(local_mid).is_err() {
            terminate_pending(
                owner_guard,
                &epoch,
                crate::RelayTermination::HandshakeRejected,
            );
            return Err(AgentHandshakeError::InvalidClientId);
        }
        let terminal_sid = connection.terminal_sid().to_owned();
        let mut rpc = match RelayRpcSession::connect(connection, identity, timeout) {
            Ok(rpc) => rpc,
            Err(error) => {
                terminate_pending(
                    owner_guard,
                    &epoch,
                    crate::RelayTermination::HandshakeRejected,
                );
                return Err(AgentHandshakeError::Rpc(error));
            }
        };
        let hello_value = match rpc.call("zcode-agent", "helloConversationV4", &[]).await {
            Ok(value) => value,
            Err(error) => {
                terminate_pending(
                    owner_guard,
                    &epoch,
                    crate::RelayTermination::HandshakeRejected,
                );
                return Err(AgentHandshakeError::Rpc(error));
            }
        };
        let hello = match parse_hello(hello_value) {
            Ok(hello) => hello,
            Err(error) => {
                rpc.terminate();
                terminate_pending(
                    owner_guard,
                    &epoch,
                    crate::RelayTermination::HandshakeRejected,
                );
                return Err(error);
            }
        };
        let initialize = initialize_args(client_id);
        let initialize_result = match rpc
            .call("zcode-agent", "initializeConversationV4", &[initialize])
            .await
        {
            Ok(value) => value,
            Err(error) => {
                terminate_pending(
                    owner_guard,
                    &epoch,
                    crate::RelayTermination::HandshakeRejected,
                );
                return Err(AgentHandshakeError::Rpc(error));
            }
        };
        if !initialize_ok(&initialize_result) {
            rpc.terminate();
            terminate_pending(
                owner_guard,
                &epoch,
                crate::RelayTermination::HandshakeRejected,
            );
            return Err(AgentHandshakeError::InitializeRejected);
        }
        let evidence = RelayHandshakeEvidence {
            device_sid: link.sid.clone(),
            device_mid: link.mid.clone(),
            authenticated_sid: link.sid.clone(),
            terminal_sid,
            pair_status: PairStatus::Matched,
            window_control_session_id,
            connection_id: hello.connection_id.clone(),
        };
        let pending = match rpc.take_attempt() {
            Some(attempt) => attempt,
            None => {
                terminate_pending(
                    owner_guard,
                    &epoch,
                    crate::RelayTermination::HandshakeRejected,
                );
                return Err(AgentHandshakeError::StaleOwner);
            }
        };
        let owner = match owner_guard.bind(pending, evidence) {
            Ok(owner) => owner,
            Err(error) => {
                rpc.terminate();
                return Err(error.into());
            }
        };
        Ok(Self {
            rpc,
            hello,
            owner,
            history: RemoteHistoryReader::new(workspace.path()),
        })
    }
}

fn terminate_pending(
    owner_guard: &mut RelayOwnerGuard,
    epoch: &RelayEpoch,
    reason: crate::RelayTermination,
) {
    let _ = owner_guard.terminate(epoch, reason);
}

fn parse_hello(value: RpcValue) -> Result<AgentV4Hello, AgentHandshakeError> {
    let RpcValue::Object(fields) = value else {
        return Err(AgentHandshakeError::InvalidHello);
    };
    let Some(RpcValue::Object(auth)) = field(&fields, "auth") else {
        return Err(AgentHandshakeError::InvalidHello);
    };
    if fields.len() != 8
        || field(&fields, "kind").and_then(string) != Some("hello")
        || !matches!(
            field(&fields, "serverTime"),
            Some(RpcValue::Int(_) | RpcValue::Number(_))
        )
        || !matches!(field(auth, "userId"), None | Some(RpcValue::String(_)))
        || !supports_resident_history(field(&fields, "capabilities"))
    {
        return Err(AgentHandshakeError::InvalidHello);
    }
    let protocol_version = field(&fields, "protocolVersion")
        .and_then(integer)
        .filter(|value| *value == i64::from(PROTOCOL_VERSION))
        .ok_or(AgentHandshakeError::InvalidHello)?;
    let client_mode = field(&fields, "clientMode")
        .and_then(string)
        .ok_or(AgentHandshakeError::InvalidHello)?;
    let delivery_profile = field(&fields, "deliveryProfile")
        .and_then(string)
        .ok_or(AgentHandshakeError::InvalidHello)?;
    if client_mode != CLIENT_MODE || delivery_profile != DELIVERY_PROFILE {
        return Err(AgentHandshakeError::InvalidHello);
    }
    let connection_id = field(&fields, "connectionId")
        .and_then(string)
        .filter(|value| valid_id(value))
        .ok_or(AgentHandshakeError::InvalidHello)?;
    Ok(AgentV4Hello {
        protocol_version: protocol_version as i32,
        connection_id: connection_id.to_owned(),
    })
}

// The only history RPC we send is resident-only. A host that ignores
// residency could wake a cold session during a passive read.
fn supports_resident_history(value: Option<&RpcValue>) -> bool {
    let Some(RpcValue::Object(capabilities)) = value else {
        return false;
    };
    ["nativeDialogs", "localTerminal", "binaryFrames"]
        .iter()
        .all(|name| matches!(field(capabilities, name), Some(RpcValue::Bool(_))))
        && matches!(
            field(capabilities, "compression").and_then(string),
            Some("none" | "permessage-deflate")
        )
        && field(capabilities, "residentRowsRange") == Some(&RpcValue::Bool(true))
}

fn initialize_args(client_id: &str) -> RpcValue {
    RpcValue::Object(vec![
        ("kind".into(), RpcValue::String("clientHello".into())),
        ("protocolVersion".into(), RpcValue::Int(PROTOCOL_VERSION)),
        ("clientId".into(), RpcValue::String(client_id.into())),
        ("clientKind".into(), RpcValue::String("web".into())),
        ("appVersion".into(), RpcValue::String("unknown".into())),
        (
            "capabilities".into(),
            RpcValue::Object(vec![("workspaceHookReviewUi".into(), RpcValue::Bool(true))]),
        ),
    ])
}

fn initialize_ok(value: &RpcValue) -> bool {
    matches!(
        value,
        RpcValue::Object(fields)
            if field(fields, "ok") == Some(&RpcValue::Bool(true))
    )
}

fn field<'a>(fields: &'a [(String, RpcValue)], name: &str) -> Option<&'a RpcValue> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

fn string(value: &RpcValue) -> Option<&str> {
    match value {
        RpcValue::String(value) => Some(value),
        _ => None,
    }
}

fn integer(value: &RpcValue) -> Option<i64> {
    match value {
        RpcValue::Int(value) => Some(i64::from(*value)),
        RpcValue::Number(value) => value.as_i64(),
        _ => None,
    }
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_BYTES
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::{
        AgentHandshakeError, VerifiedAgentRelay, initialize_args, initialize_ok, parse_hello,
    };
    use crate::bootstrap::BootstrappedRelay;
    use crate::relay_frames::{AckFrameAssembler, FrameOutcome, RelayFrameEncoder, RelayIdentity};
    use crate::rpc_codec::{
        RpcRequest, RpcValue, decode_request, encode_response, encode_value, parse_json,
        to_json_value,
    };
    use crate::{RelayConnector, RelayOwnerGuard, RelayTermination, RemoteLink, parse_link};
    use crate::{RelayRpcError, RemoteHistoryError, RemoteHistoryOptions};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;
    use url::Url;

    const LINK: &str = "https://zcode.z.ai/remote/v4?sid=device-1&mid=machine-1";
    const WORKSPACE: &str = if cfg!(windows) {
        "C:/synthetic/local-workspace"
    } else {
        "/synthetic/local-workspace"
    };
    const BRIDGE_SESSION: &str = "bridge-session-1";
    const WINDOW_SESSION: &str = "window-control-1";
    const TERMINAL_SID: &str = "terminal-1";
    const CONNECTION_ID: &str = "connection-1";
    const CLIENT_ID: &str = "stable-client-1";
    const INITIALIZE_BYTES: &[u8] = &[4, 1, 6, 200, 1, 0];

    #[derive(Clone, Copy)]
    enum HandshakeMode {
        Success,
        History,
        IdleKick,
        BadProtocol,
        BadMode,
        MissingResidentRows,
        InitializeRejected,
    }

    struct HandshakeServer {
        origin: Url,
        requests: Arc<Mutex<Vec<RpcRequest>>>,
        task: JoinHandle<()>,
    }

    fn link() -> RemoteLink {
        parse_link(LINK).unwrap()
    }

    fn identity() -> RelayIdentity {
        RelayIdentity {
            bridge_session_id: BRIDGE_SESSION.into(),
            bridge_generation: Some(4),
            recovery_id: Some("recovery-1".into()),
        }
    }

    fn history_response(request: &RpcRequest) -> Vec<u8> {
        let payload = match (request.channel.as_str(), request.method.as_str()) {
            ("project", "readTree") => {
                assert!(request.args.is_empty());
                json!({
                    "projects":[{"id":"p","name":"Project","hostId":"local","deleted":false,
                        "roots":[{"rootPath":WORKSPACE,"isPrimary":true}]}],
                    "tasks":[
                        {"taskId":"chat","hostId":"local","projectId":"p","provider":"glm","workspacePath":WORKSPACE,"archived":false},
                        {"taskId":"cold","hostId":"local","projectId":null,"provider":"glm","workspacePath":WORKSPACE,"archived":false},
                        {"taskId":"unknown","hostId":"local","workspacePath":WORKSPACE,"archived":false}
                    ]
                })
            }
            ("zcode-agent", "conversationRowsRangeV4") => {
                let [arg] = request.args.as_slice() else {
                    panic!("expected a single history request")
                };
                let fields = to_json_value(arg).unwrap();
                assert_eq!(fields["residency"], "resident-only");
                assert_eq!(fields["workspacePath"], WORKSPACE);
                assert_eq!(fields["limit"], 40);
                if fields["sessionId"] == "cold" {
                    let mut error = encode_value(&RpcValue::Array(vec![
                        RpcValue::Int(202),
                        RpcValue::Int(request.id as i32),
                    ]))
                    .unwrap();
                    let body = RpcValue::Object(vec![(
                        "message".into(),
                        RpcValue::String(
                            "session is not resident: cold (proto.sessionNotResident)".into(),
                        ),
                    )]);
                    error.extend(encode_value(&body).unwrap());
                    return error;
                }
                assert_eq!(fields["sessionId"], "chat");
                let older = fields.get("beforeRowId").is_some();
                if older {
                    assert_eq!(fields["beforeRowId"], 7);
                }
                assert_eq!(fields.as_object().unwrap().len(), if older { 5 } else { 4 });
                json!({
                    "rows":[{"rowId":if older { 2 } else { 7 }, "kind":"assistantText", "text":"answer", "visibility":"visible"}],
                    "atSeq":9,"atRevision":4,"atLogEpoch":"log","hasMore":!older
                })
            }
            _ => panic!("unexpected read action"),
        };
        let value = parse_json(&serde_json::to_vec(&payload).unwrap(), 0).unwrap();
        encode_response(request.id, &value).unwrap()
    }

    async fn server(mode: HandshakeMode) -> HandshakeServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address: SocketAddr = listener.local_addr().unwrap();
        let origin = Url::parse(&format!("ws://{address}")).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let server_requests = Arc::clone(&requests);
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            let auth = receive_json(&mut socket).await;
            assert_eq!(auth["type"], "auth_init");
            assert_eq!(auth["device_sid"], "device-1");
            send_json(
                &mut socket,
                json!({
                    "type":"auth_ack",
                    "device_sid":"device-1",
                    "terminal_sid":TERMINAL_SID,
                    "pair_status":"matched"
                }),
            )
            .await;

            let mut encoder = RelayFrameEncoder::new(identity()).unwrap();
            let mut assembler = AckFrameAssembler::new(identity()).unwrap();
            let mut polls = 0;
            for frame in encoder.encode(INITIALIZE_BYTES).unwrap() {
                send_payload(&mut socket, &frame).await;
            }

            loop {
                let Some(message) = socket.next().await else {
                    break;
                };
                let Ok(Message::Text(text)) = message else {
                    break;
                };
                let envelope: Value = serde_json::from_str(text.as_str()).unwrap();
                if envelope["type"] == "pair_status_query" {
                    polls += 1;
                    if matches!(mode, HandshakeMode::IdleKick) && polls == 2 {
                        send_json(&mut socket, json!({"type":"error","code":"KICKED"})).await;
                        break;
                    }
                    send_json(
                        &mut socket,
                        json!({"type":"pair_status_ack", "terminal_sid":TERMINAL_SID,
                        "pair_status":"matched"}),
                    )
                    .await;
                    continue;
                }
                assert_eq!(envelope["type"], "data");
                let payload = envelope["payload"].clone();
                match payload["zcode_type"].as_str() {
                    Some("rpc-frame-ack") => continue,
                    Some("rpc-frame") => {
                        let frame = serde_json::from_value(payload).unwrap();
                        let FrameOutcome::Complete { bytes, ack } =
                            assembler.accept(frame).unwrap()
                        else {
                            continue;
                        };
                        send_payload(&mut socket, &ack).await;
                        let request = decode_request(&bytes).unwrap();
                        let method = request.method.clone();
                        server_requests.lock().unwrap().push(request.clone());
                        if matches!(mode, HandshakeMode::History) && request.id >= 2 {
                            for frame in encoder.encode(&history_response(&request)).unwrap() {
                                send_payload(&mut socket, &frame).await;
                            }
                            continue;
                        }
                        let response = match method.as_str() {
                            "helloConversationV4" => hello_rpc(&hello(mode)),
                            "initializeConversationV4" => RpcValue::Object(vec![(
                                "ok".into(),
                                RpcValue::Bool(!matches!(mode, HandshakeMode::InitializeRejected)),
                            )]),
                            other => panic!("unexpected handshake method: {other}"),
                        };
                        for frame in encoder
                            .encode(&encode_response(request.id, &response).unwrap())
                            .unwrap()
                        {
                            send_payload(&mut socket, &frame).await;
                        }
                        if matches!(
                            mode,
                            HandshakeMode::BadMode
                                | HandshakeMode::BadProtocol
                                | HandshakeMode::MissingResidentRows
                        ) {
                            break;
                        }
                        if method == "initializeConversationV4"
                            && !matches!(mode, HandshakeMode::History | HandshakeMode::IdleKick)
                        {
                            break;
                        }
                    }
                    other => panic!("unexpected payload type: {other:?}"),
                }
            }
        });
        HandshakeServer {
            origin,
            requests,
            task,
        }
    }

    async fn receive_json(socket: &mut WebSocketStream<TcpStream>) -> Value {
        let message = socket.next().await.unwrap().unwrap();
        let Message::Text(text) = message else {
            panic!("expected a JSON text frame");
        };
        serde_json::from_str(text.as_str()).unwrap()
    }

    async fn send_json(socket: &mut WebSocketStream<TcpStream>, value: Value) {
        socket
            .send(Message::Text(value.to_string().into()))
            .await
            .unwrap();
    }

    async fn send_payload<T: serde::Serialize>(
        socket: &mut WebSocketStream<TcpStream>,
        payload: &T,
    ) {
        send_json(
            socket,
            json!({"type":"data","payload":payload,"client_ts":1}),
        )
        .await;
    }

    async fn connected_bootstrap(server: &HandshakeServer) -> (BootstrappedRelay, RelayOwnerGuard) {
        let connector =
            RelayConnector::for_loopback_test(server.origin.clone(), Duration::from_secs(2))
                .unwrap();
        let mut owner_guard = RelayOwnerGuard::default();
        let ticket = crate::TerminalTicket::synthetic(
            "synthetic-ticket",
            "device-1",
            "machine-1",
            Duration::from_secs(30),
        );
        let connection = connector
            .connect(ticket, &link(), "machine-1", &mut owner_guard)
            .await
            .unwrap();
        let bootstrapped = BootstrappedRelay::from_parts_for_test(
            connection,
            identity(),
            WINDOW_SESSION,
            WORKSPACE,
            "Synthetic",
        );
        (bootstrapped, owner_guard)
    }

    fn take_error<T>(result: Result<T, AgentHandshakeError>) -> AgentHandshakeError {
        match result {
            Err(error) => error,
            Ok(_) => panic!("expected Agent V4 handshake failure"),
        }
    }

    fn request_methods(requests: &Arc<Mutex<Vec<RpcRequest>>>) -> Vec<String> {
        requests
            .lock()
            .unwrap()
            .iter()
            .map(|request| request.method.clone())
            .collect()
    }

    fn assert_client_hello(request: &RpcRequest) {
        assert_eq!(request.channel, "zcode-agent");
        assert_eq!(request.method, "initializeConversationV4");
        assert_eq!(request.args.len(), 1);
        let RpcValue::Object(fields) = &request.args[0] else {
            panic!("clientHello must be an object");
        };
        let value = |name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value)
        };
        assert_eq!(value("kind"), Some(&RpcValue::String("clientHello".into())));
        assert!(match value("protocolVersion") {
            Some(RpcValue::Int(3)) => true,
            Some(RpcValue::Number(number)) => number.as_i64() == Some(3),
            _ => false,
        });
        assert_eq!(value("clientId"), Some(&RpcValue::String(CLIENT_ID.into())));
        assert_eq!(value("clientKind"), Some(&RpcValue::String("web".into())));
        assert_eq!(
            value("appVersion"),
            Some(&RpcValue::String("unknown".into()))
        );
        assert_eq!(
            value("capabilities"),
            Some(&RpcValue::Object(vec![(
                "workspaceHookReviewUi".into(),
                RpcValue::Bool(true)
            ),]))
        );
    }

    fn hello(mode: HandshakeMode) -> Value {
        let mut message = json!({
            "kind": "hello", "protocolVersion": 3, "connectionId": CONNECTION_ID,
            "clientMode": "web-remote-replayable", "deliveryProfile": "replayable",
            "serverTime": 1_798_660_000_000_i64, "auth": {},
            "capabilities": {
                "nativeDialogs": false, "localTerminal": false, "binaryFrames": true,
                "compression": "none", "residentRowsRange": true
            }
        });
        match mode {
            HandshakeMode::BadMode => message["clientMode"] = json!("desktop-continuous"),
            HandshakeMode::BadProtocol => message["protocolVersion"] = json!(4),
            HandshakeMode::MissingResidentRows => {
                message["capabilities"]
                    .as_object_mut()
                    .unwrap()
                    .remove("residentRowsRange");
            }
            _ => {}
        }
        message
    }

    fn hello_rpc(message: &Value) -> RpcValue {
        parse_json(&serde_json::to_vec(message).unwrap(), 0).unwrap()
    }

    #[test]
    fn accepts_only_replayable_v4_hello_with_connection_identity() {
        let current = hello(HandshakeMode::Success);
        let parsed = parse_hello(hello_rpc(&current)).unwrap();
        assert_eq!(parsed.protocol_version(), 3);
        assert_eq!(parsed.connection_id(), CONNECTION_ID);
        for key in current.as_object().unwrap().keys() {
            let mut incomplete = current.clone();
            incomplete.as_object_mut().unwrap().remove(key);
            assert_eq!(
                parse_hello(hello_rpc(&incomplete)),
                Err(AgentHandshakeError::InvalidHello),
                "missing {key}"
            );
        }
        for (pointer, value) in [
            ("/kind", json!("clientHello")),
            ("/serverTime", json!("123")),
            ("/auth", json!({"userId": 1})),
            ("/capabilities/nativeDialogs", json!(0)),
            ("/capabilities/compression", json!("gzip")),
            ("/capabilities/residentRowsRange", json!(false)),
            ("/capabilities/residentRowsRange", json!("true")),
        ] {
            let mut malformed = current.clone();
            *malformed.pointer_mut(pointer).unwrap() = value;
            assert_eq!(
                parse_hello(hello_rpc(&malformed)),
                Err(AgentHandshakeError::InvalidHello),
                "{pointer}"
            );
        }
    }

    #[test]
    fn initialize_payload_is_explicit_web_read_only_handshake() {
        let RpcValue::Object(fields) = initialize_args("stable-client") else {
            panic!("expected object")
        };
        assert!(fields.iter().any(|(key, value)| {
            key == "clientKind" && value == &RpcValue::String("web".into())
        }));
        assert!(fields.iter().any(|(key, value)| {
            key == "appVersion" && value == &RpcValue::String("unknown".into())
        }));
        assert!(initialize_ok(&RpcValue::Object(vec![(
            "ok".into(),
            RpcValue::Bool(true)
        )])));
        assert!(!initialize_ok(&RpcValue::Object(vec![])));
    }

    #[tokio::test]
    async fn idle_relay_checks_pairing_and_kick_closes_reads_without_another_rpc() {
        let server = server(HandshakeMode::IdleKick).await;
        let (bootstrap, mut guard) = connected_bootstrap(&server).await;
        let relay = VerifiedAgentRelay::connect(
            bootstrap,
            &link(),
            "machine-1",
            &mut guard,
            CLIENT_ID,
            Duration::from_secs(3),
        )
        .await
        .unwrap();
        let (client, monitor) = relay.monitor();
        let result = tokio::time::timeout(Duration::from_secs(14), monitor)
            .await
            .unwrap();
        assert_eq!(result, RelayRpcError::Kicked);
        assert!(client.is_closed());
        assert_eq!(client.browse().await, Err(RemoteHistoryError::RelayChanged));
        server.task.await.unwrap();
        assert_eq!(
            request_methods(&server.requests),
            ["helloConversationV4", "initializeConversationV4"]
        );
    }

    #[tokio::test]
    async fn history_is_bound_to_the_verified_relay_and_never_cold_starts_a_session() {
        let server = server(HandshakeMode::History).await;
        let (bootstrap, mut guard) = connected_bootstrap(&server).await;
        let relay = VerifiedAgentRelay::connect(
            bootstrap,
            &link(),
            "machine-1",
            &mut guard,
            CLIENT_ID,
            Duration::from_secs(4),
        )
        .await
        .unwrap();
        let (relay, monitor) = relay.monitor();
        let worker = tokio::spawn(monitor);
        let snapshot = relay.browse().await.unwrap();
        assert_eq!(snapshot.relay_generation, relay.relay_generation());
        assert_eq!(snapshot.sessions.len(), 2);
        assert!(
            !serde_json::to_string(&snapshot)
                .unwrap()
                .contains(WORKSPACE)
        );
        let mut options = RemoteHistoryOptions {
            session_id: "chat".into(),
            ..Default::default()
        };
        assert_eq!(
            relay.history_page(options.clone()).await,
            Err(RemoteHistoryError::RelayChanged)
        );
        assert_eq!(server.requests.lock().unwrap().len(), 3);
        options.relay_generation = snapshot.relay_generation;
        assert_eq!(
            relay.history_page(options.clone()).await,
            Err(RemoteHistoryError::SessionNotFound)
        );
        options.session_id = "cold".into();
        assert_eq!(
            relay.history_page(options.clone()).await,
            Err(RemoteHistoryError::Rpc(RelayRpcError::SessionNotResident))
        );
        assert!(!relay.is_closed());
        options.project_id = Some("p".into());
        options.session_id = "chat".into();
        let first = relay.history_page(options.clone()).await.unwrap();
        assert_eq!(first.messages[0].id, "chat:7");
        assert_eq!(first.history.relay_generation, snapshot.relay_generation);
        options.before_row_id = first.history.before_row_id;
        options.revision = Some(first.history.revision);
        options.log_epoch = Some(first.history.log_epoch);
        let second = relay.history_page(options.clone()).await.unwrap();
        assert_eq!(second.messages[0].id, "chat:2");
        assert!(!second.history.has_more);
        assert_eq!(
            relay.history_page(options).await,
            Err(RemoteHistoryError::InvalidCursor)
        );
        drop(relay);
        assert_eq!(worker.await.unwrap(), RelayRpcError::Disconnected);
        server.task.await.unwrap();
        assert_eq!(
            request_methods(&server.requests),
            [
                "helloConversationV4",
                "initializeConversationV4",
                "readTree",
                "readTree",
                "readTree",
                "conversationRowsRangeV4",
                "readTree",
                "conversationRowsRangeV4",
                "readTree",
                "conversationRowsRangeV4"
            ]
        );
    }

    #[tokio::test]
    async fn binds_owner_only_after_valid_hello_and_initialize() {
        let server = server(HandshakeMode::Success).await;
        let (bootstrapped, mut owner_guard) = connected_bootstrap(&server).await;
        let verified = VerifiedAgentRelay::connect(
            bootstrapped,
            &link(),
            "machine-1",
            &mut owner_guard,
            CLIENT_ID,
            Duration::from_secs(2),
        )
        .await
        .unwrap();

        assert_eq!(verified.hello().protocol_version(), 3);
        assert_eq!(verified.hello().connection_id(), CONNECTION_ID);
        let owner = verified.owner();
        assert_eq!(owner.sid(), "device-1");
        assert_eq!(owner.mid(), "machine-1");
        assert_eq!(owner.terminal_sid(), TERMINAL_SID);
        assert_eq!(owner.window_control_session_id(), WINDOW_SESSION);
        assert_eq!(owner.connection_id(), CONNECTION_ID);
        assert!(owner_guard.is_current(owner));

        let requests = server.requests.clone();
        drop(verified);
        let _ = server.task.await;
        assert_eq!(
            request_methods(&requests),
            vec![
                "helloConversationV4".to_owned(),
                "initializeConversationV4".to_owned()
            ]
        );
        let requests = requests.lock().unwrap();
        assert_client_hello(&requests[1]);
    }

    #[tokio::test]
    async fn incompatible_hello_leaves_pending_attempt_unbound_and_terminal() {
        for mode in [
            HandshakeMode::BadMode,
            HandshakeMode::BadProtocol,
            HandshakeMode::MissingResidentRows,
        ] {
            let server = server(mode).await;
            let (bootstrapped, mut owner_guard) = connected_bootstrap(&server).await;
            let error = take_error(
                VerifiedAgentRelay::connect(
                    bootstrapped,
                    &link(),
                    "machine-1",
                    &mut owner_guard,
                    CLIENT_ID,
                    Duration::from_secs(2),
                )
                .await,
            );
            assert_eq!(error, AgentHandshakeError::InvalidHello);
            assert!(owner_guard.current_owner().is_none());
            assert_eq!(
                owner_guard.last_termination().map(|(_, reason)| reason),
                Some(RelayTermination::HandshakeRejected)
            );
            let requests = server.requests.clone();
            let _ = server.task.await;
            assert_eq!(
                request_methods(&requests),
                vec!["helloConversationV4".to_owned()]
            );
        }
    }

    #[tokio::test]
    async fn rejected_initialize_leaves_owner_unbound_and_sends_no_write_command() {
        let server = server(HandshakeMode::InitializeRejected).await;
        let (bootstrapped, mut owner_guard) = connected_bootstrap(&server).await;
        let error = take_error(
            VerifiedAgentRelay::connect(
                bootstrapped,
                &link(),
                "machine-1",
                &mut owner_guard,
                CLIENT_ID,
                Duration::from_secs(2),
            )
            .await,
        );
        assert_eq!(error, AgentHandshakeError::InitializeRejected);
        assert!(owner_guard.current_owner().is_none());
        assert_eq!(
            owner_guard.last_termination().map(|(_, reason)| reason),
            Some(RelayTermination::HandshakeRejected)
        );
        let requests = server.requests.clone();
        let _ = server.task.await;
        assert_eq!(
            request_methods(&requests),
            vec![
                "helloConversationV4".to_owned(),
                "initializeConversationV4".to_owned()
            ]
        );
        let requests = requests.lock().unwrap();
        assert_client_hello(&requests[1]);
    }
}
