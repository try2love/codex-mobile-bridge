use crate::bootstrap::BootstrapError;
use crate::http::TerminalTicket;
use crate::relay::RelayConnector;
use crate::{RelayError, RelayIdentity, RelayOwnerGuard, RelayTermination, RemoteLink, parse_link};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

const LINK: &str = "https://zcode.z.ai/remote/v4?sid=device-1&mid=machine-1";
const WORKSPACE: &str = "/synthetic/local-workspace";

#[derive(Clone, Copy)]
enum ServerMode {
    SuccessWithEarlyFrame,
    WrongRequestId,
    WrongBridgeIdentity,
    Kicked,
}

struct TestServer {
    origin: Url,
    task: JoinHandle<()>,
}

async fn server(mode: ServerMode) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address: SocketAddr = listener.local_addr().unwrap();
    let origin = Url::parse(&format!("ws://{address}")).unwrap();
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
                "terminal_sid":"terminal-1",
                "pair_status":"matched"
            }),
        )
        .await;

        let bootstrap = receive_request(&mut socket, "bootstrap-request").await;
        match mode {
            ServerMode::WrongRequestId => {
                send_json(
                    &mut socket,
                    data_payload(json!({
                        "zcode_type":"bootstrap-response",
                        "requestId":"another-request",
                        "success":true,
                        "result":{
                            "windowControlSessionId":"window-control-1",
                            "workspaces":[{"kind":"local","workspacePath":WORKSPACE}]
                        }
                    })),
                )
                .await;
                let _ = tokio::time::timeout(Duration::from_secs(1), socket.next()).await;
                return;
            }
            ServerMode::Kicked => {
                send_json(
                    &mut socket,
                    json!({"type":"error","code":"KICKED","message":"synthetic"}),
                )
                .await;
                let _ = tokio::time::timeout(Duration::from_secs(1), socket.next()).await;
                return;
            }
            ServerMode::SuccessWithEarlyFrame | ServerMode::WrongBridgeIdentity => {
                send_json(
                    &mut socket,
                    data_payload(json!({
                        "zcode_type":"bootstrap-response",
                        "requestId":bootstrap["requestId"],
                        "success":true,
                        "result":{
                            "windowControlSessionId":"window-control-1",
                            "workspaces":[{"kind":"local","workspacePath":WORKSPACE}]
                        }
                    })),
                )
                .await;
            }
        }

        let list = receive_request(&mut socket, "workspace-list-request").await;
        send_json(
            &mut socket,
            data_payload(json!({
                "zcode_type":"workspace-list-response",
                "requestId":list["requestId"],
                "success":true,
                "result":{
                    "windowControlSessionId":"window-control-1",
                    "workspaces":[
                        {"kind":"remote","workspacePath":"/synthetic/remote-workspace"},
                        {"kind":"local","workspacePath":WORKSPACE,"label":"Synthetic"}
                    ]
                }
            })),
        )
        .await;

        let bridge_open = receive_request(&mut socket, "workspace-bridge-open").await;
        assert_eq!(
            bridge_open["terminalClientSessionId"],
            bootstrap["terminalClientSessionId"]
        );
        assert_eq!(bridge_open["workspaceKey"], WORKSPACE);
        let bridge_id = bridge_open["bridgeSessionId"].as_str().unwrap();

        if matches!(mode, ServerMode::SuccessWithEarlyFrame) {
            let mut encoder = crate::RelayFrameEncoder::new(RelayIdentity {
                bridge_session_id: bridge_id.to_owned(),
                bridge_generation: Some(7),
                recovery_id: Some("recovery-1".into()),
            })
            .unwrap();
            let frame = encoder.encode(b"synthetic early rpc frame").unwrap();
            send_json(
                &mut socket,
                data_payload(serde_json::to_value(&frame[0]).unwrap()),
            )
            .await;
        }

        let ready_id = if matches!(mode, ServerMode::WrongBridgeIdentity) {
            "foreign-bridge"
        } else {
            bridge_id
        };
        send_json(
            &mut socket,
            data_payload(json!({
                "zcode_type":"workspace-bridge-ready",
                "requestId":bridge_open["requestId"],
                "success":true,
                "bridgeSessionId":bridge_id,
                "bridge":{
                    "bridgeSessionId":ready_id,
                    "kind":"local",
                    "workspaceKey":WORKSPACE,
                    "workspacePath":WORKSPACE,
                    "bridgeGeneration":7,
                    "recoveryId":"recovery-1"
                }
            })),
        )
        .await;
        let _ = tokio::time::timeout(Duration::from_secs(1), socket.next()).await;
    });
    TestServer { origin, task }
}

fn link() -> RemoteLink {
    parse_link(LINK).unwrap()
}

fn ticket() -> TerminalTicket {
    TerminalTicket::synthetic(
        "synthetic-ticket",
        "device-1",
        "machine-1",
        Duration::from_secs(30),
    )
}

async fn connect(server: &TestServer) -> (crate::RelayConnection, RelayOwnerGuard) {
    let connector =
        RelayConnector::for_loopback_test(server.origin.clone(), Duration::from_secs(1)).unwrap();
    let mut owner_guard = RelayOwnerGuard::default();
    let connection = connector
        .connect(ticket(), &link(), "machine-1", &mut owner_guard)
        .await
        .unwrap();
    (connection, owner_guard)
}

async fn receive_json(socket: &mut WebSocketStream<TcpStream>) -> Value {
    let message = socket.next().await.unwrap().unwrap();
    let Message::Text(text) = message else {
        panic!("expected a text frame");
    };
    serde_json::from_str(text.as_str()).unwrap()
}

async fn receive_request(socket: &mut WebSocketStream<TcpStream>, kind: &str) -> Value {
    let message = receive_json(socket).await;
    assert_eq!(message["type"], "data");
    let payload = &message["payload"];
    assert_eq!(payload["zcode_type"], kind);
    assert!(payload.get("taskId").is_none());
    assert!(payload.get("projectId").is_none());
    assert!(payload.get("workspaceIdentity").is_none());
    assert!(payload.get("remoteSessionId").is_none());
    assert!(!matches!(
        payload["zcode_type"].as_str(),
        Some("rpc-request" | "task-list-request" | "project-list-request")
    ));
    assert!(
        payload["requestId"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    );
    payload.clone()
}

async fn send_json(socket: &mut WebSocketStream<TcpStream>, message: Value) {
    socket
        .send(Message::Text(message.to_string().into()))
        .await
        .unwrap();
}

fn data_payload(payload: Value) -> Value {
    json!({"type":"data","payload":payload})
}

#[tokio::test]
async fn matched_pair_bootstraps_only_listed_local_workspace_and_buffers_early_frames() {
    let server = server(ServerMode::SuccessWithEarlyFrame).await;
    let (connection, mut owner_guard) = connect(&server).await;
    let bootstrapped = connection
        .bootstrap(&mut owner_guard, Duration::from_secs(1))
        .await
        .unwrap();

    assert!(!bootstrapped.identity().bridge_session_id.is_empty());
    assert_eq!(bootstrapped.window_control_session_id(), "window-control-1");
    assert_eq!(bootstrapped.workspace().path(), WORKSPACE);
    assert_eq!(bootstrapped.workspace().label(), "Synthetic");
    assert!(owner_guard.current_owner().is_none());

    let (mut connection, identity, _, _) = bootstrapped.into_parts();
    assert!(owner_guard.is_pending(connection.attempt()));
    let early = connection.take_buffered_payloads();
    assert_eq!(early.len(), 1);
    assert_eq!(early[0]["zcode_type"], "rpc-frame");
    assert_eq!(early[0]["bridgeSessionId"], identity.bridge_session_id);
    drop(connection);
    server.task.await.unwrap();
}

#[tokio::test]
async fn wrong_request_id_is_ignored_until_timeout_and_clears_pending_owner() {
    let server = server(ServerMode::WrongRequestId).await;
    let (connection, mut owner_guard) = connect(&server).await;
    let epoch = connection.attempt().epoch().clone();

    let result = connection
        .bootstrap(&mut owner_guard, Duration::from_millis(60))
        .await;
    assert_eq!(take_bootstrap_error(result), BootstrapError::Timeout);
    assert!(owner_guard.current_owner().is_none());
    assert_eq!(
        owner_guard
            .last_termination()
            .map(|(value, reason)| (value.value(), reason)),
        Some((epoch.value(), RelayTermination::TimedOut))
    );
    server.task.await.unwrap();
}

#[tokio::test]
async fn mismatched_bridge_ready_identity_rejects_bootstrap_without_binding_owner() {
    let server = server(ServerMode::WrongBridgeIdentity).await;
    let (connection, mut owner_guard) = connect(&server).await;

    let result = connection
        .bootstrap(&mut owner_guard, Duration::from_secs(1))
        .await;
    assert_eq!(
        take_bootstrap_error(result),
        BootstrapError::WorkspaceMismatch
    );
    assert!(owner_guard.current_owner().is_none());
    assert_eq!(
        owner_guard.last_termination().map(|(_, reason)| reason),
        Some(RelayTermination::HandshakeRejected)
    );
    server.task.await.unwrap();
}

#[tokio::test]
async fn kicked_during_bootstrap_terminates_the_attempt_without_owner_binding() {
    let server = server(ServerMode::Kicked).await;
    let (connection, mut owner_guard) = connect(&server).await;

    let result = connection
        .bootstrap(&mut owner_guard, Duration::from_secs(1))
        .await;
    assert_eq!(take_bootstrap_error(result), BootstrapError::Kicked);
    assert!(owner_guard.current_owner().is_none());
    assert_eq!(
        owner_guard.last_termination().map(|(_, reason)| reason),
        Some(RelayTermination::Kicked)
    );
    server.task.await.unwrap();
}

fn take_bootstrap_error(
    result: Result<crate::BootstrappedRelay, BootstrapError>,
) -> BootstrapError {
    match result {
        Err(error) => error,
        Ok(_) => panic!("expected bootstrap to fail"),
    }
}

#[test]
fn loopback_connector_rejects_non_loopback_test_origin() {
    let origin = Url::parse("ws://example.invalid").unwrap();
    assert!(matches!(
        RelayConnector::for_loopback_test(origin, Duration::from_secs(1)),
        Err(RelayError::TransportFailed)
    ));
}
