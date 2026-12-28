use crate::{RelayConnection, RelayIdentity, RelayOwnerGuard, RelayTermination};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::fmt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::time::{sleep_until, timeout_at};
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

const MAX_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_EARLY_BYTES: usize = 2 * MAX_FRAME_BYTES;
const MAX_WORKSPACES: usize = 1024;
const PAIR_POLL_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteWorkspace {
    path: String,
    label: String,
}

impl RemoteWorkspace {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn label(&self) -> &str {
        &self.label
    }
}

pub struct BootstrappedRelay {
    connection: RelayConnection,
    identity: RelayIdentity,
    window_control_session_id: String,
    workspace: RemoteWorkspace,
}

impl BootstrappedRelay {
    pub fn identity(&self) -> &RelayIdentity {
        &self.identity
    }

    pub fn window_control_session_id(&self) -> &str {
        &self.window_control_session_id
    }

    pub fn workspace(&self) -> &RemoteWorkspace {
        &self.workspace
    }

    pub fn into_parts(self) -> (RelayConnection, RelayIdentity, String, RemoteWorkspace) {
        (
            self.connection,
            self.identity,
            self.window_control_session_id,
            self.workspace,
        )
    }

    #[cfg(test)]
    pub(crate) fn from_parts_for_test(
        connection: RelayConnection,
        identity: RelayIdentity,
        window_control_session_id: &str,
        workspace_path: &str,
        workspace_label: &str,
    ) -> Self {
        Self {
            connection,
            identity,
            window_control_session_id: window_control_session_id.to_owned(),
            workspace: RemoteWorkspace {
                path: workspace_path.to_owned(),
                label: workspace_label.to_owned(),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootstrapError {
    InvalidTimeout,
    StaleOwner,
    InvalidResponse,
    UnavailableWorkspace,
    WorkspaceMismatch,
    TerminalMismatch,
    EarlyFramesTooLarge,
    RemoteRejected,
    Kicked,
    Timeout,
    Disconnected,
    TransportFailed,
}

impl fmt::Display for BootstrapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "ZCode 工作区读取超时配置无效。",
            Self::StaleOwner => "ZCode Relay 连接尝试已失效。",
            Self::InvalidResponse => "ZCode 工作区响应格式无效。",
            Self::UnavailableWorkspace => "ZCode 没有可读取的本机工作区。",
            Self::WorkspaceMismatch => "ZCode 工作区连接身份不匹配。",
            Self::TerminalMismatch => "ZCode Relay 终端身份发生变化。",
            Self::EarlyFramesTooLarge => "ZCode 工作区初始化缓冲超出限制。",
            Self::RemoteRejected => "ZCode 拒绝了工作区读取。",
            Self::Kicked => "ZCode Relay 终端已被替换。",
            Self::Timeout => "ZCode 工作区初始化超时。",
            Self::Disconnected => "ZCode Relay 连接已断开。",
            Self::TransportFailed => "ZCode 工作区传输失败。",
        })
    }
}

impl std::error::Error for BootstrapError {}

impl RelayConnection {
    pub async fn bootstrap(
        mut self,
        owner_guard: &mut RelayOwnerGuard,
        timeout: Duration,
    ) -> Result<BootstrappedRelay, BootstrapError> {
        if timeout.is_zero() || timeout > MAX_TIMEOUT {
            return Err(BootstrapError::InvalidTimeout);
        }
        if !owner_guard.is_pending(self.attempt()) {
            return Err(BootstrapError::StaleOwner);
        }
        let epoch = self.attempt().epoch().clone();
        let deadline = Instant::now() + timeout;
        let result = bootstrap(&mut self, deadline).await;
        match result {
            Ok((identity, window_control_session_id, workspace)) => Ok(BootstrappedRelay {
                connection: self,
                identity,
                window_control_session_id,
                workspace,
            }),
            Err(error) => {
                let reason = match error {
                    BootstrapError::Kicked => RelayTermination::Kicked,
                    BootstrapError::Timeout => RelayTermination::TimedOut,
                    BootstrapError::Disconnected => RelayTermination::Disconnected,
                    _ => RelayTermination::HandshakeRejected,
                };
                owner_guard.terminate(&epoch, reason);
                let _ = timeout_at(
                    (Instant::now() + Duration::from_millis(200)).into(),
                    self.socket.close(None),
                )
                .await;
                Err(error)
            }
        }
    }
}

async fn bootstrap(
    connection: &mut RelayConnection,
    deadline: Instant,
) -> Result<(RelayIdentity, String, RemoteWorkspace), BootstrapError> {
    let terminal_client_session_id = Uuid::new_v4().to_string();
    let mut transport = BootstrapTransport {
        next_query: connection.last_pair_ack + PAIR_POLL_INTERVAL,
        connection,
        deadline,
        early_bytes: 0,
    };
    let initial = transport
        .request(
            json!({
                "zcode_type":"bootstrap-request",
                "terminalClientSessionId":terminal_client_session_id
            }),
            "bootstrap-response",
            None,
        )
        .await?;
    let result = successful_result(&initial)?;
    let window_control_session_id = result
        .get("windowControlSessionId")
        .and_then(Value::as_str)
        .filter(|value| valid_id(value))
        .ok_or(BootstrapError::InvalidResponse)?
        .to_owned();
    validate_workspace_list(result.get("workspaces"))?;

    let listed = transport
        .request(
            json!({"zcode_type":"workspace-list-request"}),
            "workspace-list-response",
            None,
        )
        .await?;
    let result = successful_result(&listed)?;
    if result
        .get("windowControlSessionId")
        .is_some_and(|value| value.as_str() != Some(&window_control_session_id))
    {
        return Err(BootstrapError::WorkspaceMismatch);
    }
    let workspace = select_workspace(validate_workspace_list(result.get("workspaces"))?)?;
    let bridge_session_id = Uuid::new_v4().to_string();
    let ready = transport
        .request(
            json!({
                "zcode_type":"workspace-bridge-open",
                "terminalClientSessionId":terminal_client_session_id,
                "bridgeSessionId":bridge_session_id,
                "workspaceKey":workspace.path
            }),
            "workspace-bridge-ready",
            Some(&bridge_session_id),
        )
        .await?;
    let identity = verify_bridge(&ready, &bridge_session_id, &workspace.path)?;
    Ok((identity, window_control_session_id, workspace))
}

struct BootstrapTransport<'a> {
    connection: &'a mut RelayConnection,
    deadline: Instant,
    next_query: Instant,
    early_bytes: usize,
}

impl BootstrapTransport<'_> {
    async fn request(
        &mut self,
        mut payload: Value,
        response_type: &str,
        opening_bridge: Option<&str>,
    ) -> Result<Value, BootstrapError> {
        let request_id = Uuid::new_v4().to_string();
        payload["requestId"] = json!(request_id);
        self.send(json!({"type":"data","payload":payload})).await?;
        let mut unrelated = 0usize;
        loop {
            let heartbeat_deadline = self.connection.last_pair_ack + HEARTBEAT_TIMEOUT;
            if Instant::now() >= self.deadline.min(heartbeat_deadline) {
                return Err(BootstrapError::Timeout);
            }
            let next_deadline = self.deadline.min(self.next_query).min(heartbeat_deadline);
            let message = tokio::select! {
                _ = sleep_until(next_deadline.into()) => {
                    let now = Instant::now();
                    if now >= self.deadline || now >= heartbeat_deadline {
                        return Err(BootstrapError::Timeout);
                    }
                    self.send(json!({"type":"pair_status_query"})).await?;
                    self.next_query = Instant::now() + PAIR_POLL_INTERVAL;
                    continue;
                }
                message = self.connection.socket.next() => {
                    message.ok_or(BootstrapError::Disconnected)?
                        .map_err(|_| BootstrapError::TransportFailed)?
                }
            };
            let text = match message {
                Message::Text(text) if text.len() <= MAX_FRAME_BYTES => text,
                Message::Ping(bytes) => {
                    timeout_at(
                        self.deadline.into(),
                        self.connection.socket.send(Message::Pong(bytes)),
                    )
                    .await
                    .map_err(|_| BootstrapError::Timeout)?
                    .map_err(|_| BootstrapError::TransportFailed)?;
                    continue;
                }
                Message::Pong(_) => continue,
                Message::Close(_) => return Err(BootstrapError::Disconnected),
                _ => return Err(BootstrapError::InvalidResponse),
            };
            let message: Value =
                serde_json::from_str(text.as_str()).map_err(|_| BootstrapError::InvalidResponse)?;
            match message.get("type").and_then(Value::as_str) {
                Some("error") => {
                    return Err(
                        if message.get("code").and_then(Value::as_str) == Some("KICKED") {
                            BootstrapError::Kicked
                        } else {
                            BootstrapError::RemoteRejected
                        },
                    );
                }
                Some("pair_status_ack") => {
                    if message.get("terminal_sid").and_then(Value::as_str)
                        != Some(self.connection.terminal_sid())
                        || message.get("pair_status").and_then(Value::as_str) != Some("matched")
                    {
                        return Err(BootstrapError::TerminalMismatch);
                    }
                    self.connection.last_pair_ack = Instant::now();
                }
                Some("data") => {
                    let payload = message
                        .get("payload")
                        .ok_or(BootstrapError::InvalidResponse)?;
                    let kind = payload.get("zcode_type").and_then(Value::as_str);
                    if matches!(kind, Some("rpc-frame" | "rpc-frame-ack")) {
                        if opening_bridge.is_none()
                            || payload.get("bridgeSessionId").and_then(Value::as_str)
                                != opening_bridge
                        {
                            return Err(BootstrapError::WorkspaceMismatch);
                        }
                        self.early_bytes = self
                            .early_bytes
                            .checked_add(text.len())
                            .filter(|length| *length <= MAX_EARLY_BYTES)
                            .ok_or(BootstrapError::EarlyFramesTooLarge)?;
                        self.connection.buffer_payload(payload.clone());
                        continue;
                    }
                    if payload.get("requestId").and_then(Value::as_str) == Some(&request_id) {
                        if matches!(kind, Some("app-error" | "workspace-bridge-error")) {
                            return Err(BootstrapError::RemoteRejected);
                        }
                        if kind == Some(response_type) {
                            return Ok(payload.clone());
                        }
                    }
                    unrelated += 1;
                    if unrelated > 128 {
                        return Err(BootstrapError::InvalidResponse);
                    }
                }
                _ => return Err(BootstrapError::InvalidResponse),
            }
        }
    }

    async fn send(&mut self, mut message: Value) -> Result<(), BootstrapError> {
        message["client_ts"] = json!(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| BootstrapError::InvalidResponse)?
                .as_secs()
        );
        let text = serde_json::to_string(&message).map_err(|_| BootstrapError::InvalidResponse)?;
        if text.len() > MAX_FRAME_BYTES {
            return Err(BootstrapError::InvalidResponse);
        }
        timeout_at(
            self.deadline.into(),
            self.connection.socket.send(Message::Text(text.into())),
        )
        .await
        .map_err(|_| BootstrapError::Timeout)?
        .map_err(|_| BootstrapError::TransportFailed)
    }
}

fn successful_result(response: &Value) -> Result<&Value, BootstrapError> {
    if response.get("success").and_then(Value::as_bool) != Some(true) {
        return Err(BootstrapError::RemoteRejected);
    }
    response
        .get("result")
        .filter(|value| value.is_object())
        .ok_or(BootstrapError::InvalidResponse)
}

fn validate_workspace_list(value: Option<&Value>) -> Result<&[Value], BootstrapError> {
    value
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= MAX_WORKSPACES)
        .map(Vec::as_slice)
        .ok_or(BootstrapError::InvalidResponse)
}

fn select_workspace(rows: &[Value]) -> Result<RemoteWorkspace, BootstrapError> {
    rows.iter()
        .find_map(|row| {
            if row.get("kind").and_then(Value::as_str) != Some("local")
                || !empty_identity(row.get("workspaceIdentity"))
                || !empty_identity(row.get("remoteSessionId"))
            {
                return None;
            }
            let path = row
                .get("workspacePath")
                .and_then(Value::as_str)
                .filter(|value| valid_path(value))?;
            let label = row
                .get("label")
                .and_then(Value::as_str)
                .filter(|value| value.len() <= 512 && !value.chars().any(char::is_control))
                .unwrap_or_default();
            Some(RemoteWorkspace {
                path: path.to_owned(),
                label: label.to_owned(),
            })
        })
        .ok_or(BootstrapError::UnavailableWorkspace)
}

fn verify_bridge(response: &Value, id: &str, path: &str) -> Result<RelayIdentity, BootstrapError> {
    let bridge = response
        .get("bridge")
        .filter(|value| value.is_object())
        .ok_or(BootstrapError::WorkspaceMismatch)?;
    if response.get("bridgeSessionId").and_then(Value::as_str) != Some(id)
        || bridge.get("bridgeSessionId").and_then(Value::as_str) != Some(id)
        || bridge.get("kind").and_then(Value::as_str) != Some("local")
        || bridge.get("workspaceKey").and_then(Value::as_str) != Some(path)
        || bridge.get("workspacePath").and_then(Value::as_str) != Some(path)
        || !empty_identity(bridge.get("workspaceIdentity"))
        || !empty_identity(bridge.get("remoteSessionId"))
    {
        return Err(BootstrapError::WorkspaceMismatch);
    }
    let generation = match bridge.get("bridgeGeneration") {
        None => None,
        Some(value) => Some(
            value
                .as_u64()
                .filter(|value| *value <= crate::relay_frames::MAX_SAFE_INTEGER)
                .ok_or(BootstrapError::WorkspaceMismatch)?,
        ),
    };
    let recovery_id = match bridge.get("recoveryId") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|value| valid_transport_id(value))
                .ok_or(BootstrapError::WorkspaceMismatch)?
                .to_owned(),
        ),
    };
    Ok(RelayIdentity {
        bridge_session_id: id.to_owned(),
        bridge_generation: generation,
        recovery_id,
    })
}

fn empty_identity(value: Option<&Value>) -> bool {
    value.is_none_or(|value| value.is_null() || value.as_str() == Some(""))
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn valid_transport_id(value: &str) -> bool {
    valid_id(value)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
}

fn valid_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::{BootstrapError, select_workspace, verify_bridge};
    use serde_json::json;

    #[test]
    fn selects_only_listed_local_workspace_without_remote_identity() {
        let rows = json!([
            {"kind":"remote","workspacePath":"/remote"},
            {"kind":"local","workspacePath":"/bound","workspaceIdentity":"foreign"},
            {"kind":"local","workspacePath":"/fixture","label":"Fixture"}
        ]);
        let selected = select_workspace(rows.as_array().unwrap()).unwrap();
        assert_eq!(selected.path(), "/fixture");
        assert_eq!(selected.label(), "Fixture");
        assert_eq!(
            select_workspace(&[]),
            Err(BootstrapError::UnavailableWorkspace)
        );
    }

    #[test]
    fn bridge_ready_must_echo_exact_native_identity() {
        let ready = json!({"bridgeSessionId":"bridge-1","bridge":{
            "bridgeSessionId":"bridge-1","kind":"local","workspaceKey":"/fixture",
            "workspacePath":"/fixture","bridgeGeneration":7,"recoveryId":"recovery-1"
        }});
        let identity = verify_bridge(&ready, "bridge-1", "/fixture").unwrap();
        assert_eq!(identity.bridge_generation, Some(7));
        assert_eq!(identity.recovery_id.as_deref(), Some("recovery-1"));
        for field in ["bridgeSessionId", "workspaceKey", "workspacePath", "kind"] {
            let mut changed = ready.clone();
            changed["bridge"][field] = json!("foreign");
            assert_eq!(
                verify_bridge(&changed, "bridge-1", "/fixture"),
                Err(BootstrapError::WorkspaceMismatch)
            );
        }
    }
}
