//! Private provider protocol. The caller must authenticate the OS peer before
//! entering this function; a claimed PID or a token alone is never admission.
use super::{Frames, HostedControl, HostedIdentity, MAX_CONTROL_REQUESTS, write_frame};
use crate::app_server::AppServerError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    task::JoinSet,
};
use uuid::Uuid;

pub const PROTOCOL: &str = "cmb-codex-hosted/1";
const MAX_CONNECTION_REQUESTS: usize = 4096;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

// There is deliberately no version negotiation or legacy message decoder.
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum ClientFrame {
    Hello {
        protocol: String,
        generation: Uuid,
        token: String,
    },
    Request {
        id: u64,
        generation: Uuid,
        method: String,
        params: Value,
        execution: bool,
    },
    Respond {
        id: u64,
        generation: Uuid,
        request_id: Value,
        thread: Uuid,
        turn: String,
        result: Value,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum ServerFrame {
    Hello {
        protocol: String,
        identity: HostedIdentity,
        pending: Vec<Value>,
    },
    Reply {
        id: u64,
        result: Result<Value, AppServerError>,
    },
    Event {
        generation: Uuid,
        value: Value,
    },
}

pub(super) fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Hosted Desktop 控制身份或协议已变化",
    )
}
pub(super) async fn send<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> io::Result<()> {
    tokio::time::timeout(
        Duration::from_secs(5),
        write_frame(
            writer,
            &serde_json::to_value(value).map_err(io::Error::other)?,
        ),
    )
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Hosted Desktop 传输超时"))?
}

/// `verify` rechecks the admitted exact process chain, private record and home
/// object. Disconnecting this connection drops only its outstanding waiters.
pub(crate) async fn serve_admitted<S, F>(
    stream: S,
    control: HostedControl,
    expected: HostedIdentity,
    token: &str,
    verify: F,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    F: Fn() -> io::Result<()> + Send + Sync,
{
    verify()?;
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = Frames::with_limit(reader, 8192);
    let hello = tokio::time::timeout(Duration::from_secs(5), reader.next())
        .await
        .map_err(|_| invalid())??
        .ok_or_else(invalid)?;
    let hello: ClientFrame = serde_json::from_value(hello).map_err(|_| invalid())?;
    match hello {
        ClientFrame::Hello {
            protocol,
            generation,
            token: supplied,
        } if protocol == PROTOCOL && generation == expected.generation && supplied == token => {}
        _ => return Err(invalid()),
    }
    verify()?;
    if control.identity().as_ref() != Some(&expected) {
        return Err(invalid());
    }
    // Subscribe before acknowledging, so no post-handshake approval is lost.
    let mut events = control.subscribe();
    let mut state = control.state.clone();
    let pending = control
        .pending_requests(expected.generation)
        .await
        .map_err(|_| invalid())?;
    verify()?;
    send(
        &mut writer,
        &ServerFrame::Hello {
            protocol: PROTOCOL.into(),
            identity: expected.clone(),
            pending,
        },
    )
    .await?;
    reader.limit = 16 * 1024 * 1024;
    let mut requests = JoinSet::new();
    let mut seen = HashSet::new();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            changed = state.changed() => {
                if changed.is_err() || state.borrow().as_ref() != Some(&expected) { return Err(invalid()); }
            }
            _ = heartbeat.tick() => verify()?,
            event = events.recv() => {
                let value = event.map_err(|_| invalid())?;
                if control.identity().as_ref() != Some(&expected) { return Err(invalid()); }
                send(&mut writer, &ServerFrame::Event { generation: expected.generation, value }).await?;
            }
            reply = requests.join_next(), if !requests.is_empty() => {
                let (id, result) = reply.ok_or_else(invalid)?.map_err(|_| invalid())?;
                verify()?;
                send(&mut writer, &ServerFrame::Reply { id, result }).await?;
            }
            value = reader.next() => {
                let Some(value) = value? else { return Ok(()); };
                verify()?;
                if control.identity().as_ref() != Some(&expected) { return Err(invalid()); }
                let frame: ClientFrame = serde_json::from_value(value).map_err(|_| invalid())?;
                let (id, generation) = match &frame {
                    ClientFrame::Request { id, generation, .. } | ClientFrame::Respond { id, generation, .. } => (*id, *generation),
                    ClientFrame::Hello { .. } => return Err(invalid()),
                };
                if id == 0 || generation != expected.generation || seen.len() >= MAX_CONNECTION_REQUESTS || !seen.insert(id) { return Err(invalid()); }
                if requests.len() >= MAX_CONTROL_REQUESTS {
                    send(&mut writer, &ServerFrame::Reply { id, result: Err(AppServerError::NotSent("Hosted Desktop 控制请求已满".into())) }).await?;
                    continue;
                }
                let control = control.clone();
                requests.spawn(async move {
                    let result = match frame {
                        ClientFrame::Request { method, params, execution, .. } => {
                            control.request(generation, &method, params, execution, REQUEST_TIMEOUT).await.and_then(native_result)
                        }
                        ClientFrame::Respond { request_id, thread, turn, result, .. } => {
                            control.respond(generation, request_id, thread, turn, result, REQUEST_TIMEOUT).await
                        }
                        ClientFrame::Hello { .. } => unreachable!(),
                    };
                    (id, result)
                });
            }
        }
    }
}

fn native_result(value: Value) -> Result<Value, AppServerError> {
    if let Some(error) = value.get("error") {
        let code = error["code"].as_i64();
        let message = error["message"]
            .as_str()
            .unwrap_or("Codex 原生请求失败")
            .to_owned();
        return Err(if code == Some(-32601) {
            AppServerError::Unsupported(message)
        } else {
            AppServerError::Server { code, message }
        });
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| AppServerError::Protocol("原生响应缺少结果".into()))
}
