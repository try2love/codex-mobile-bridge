use super::{Operation, Shared};
use crate::{terminals::pty::SocketSession, updates::valid_protocol};
use axum::{
    extract::{
        FromRequestParts, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::time::{Instant, timeout};
use uuid::Uuid;

const PROTOCOL: &str = "terminal.v1";

pub(super) async fn upgrade(
    service: Shared,
    mut parts: Parts,
    session: Arc<dyn SocketSession>,
    after: u64,
    csrf: &str,
) -> Response {
    if !valid_protocol(&parts.headers, PROTOCOL, csrf) || !session.authorized() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &service).await {
        Ok(upgrade) => upgrade,
        Err(rejection) => return rejection.into_response(),
    };
    let Ok(permit) = service.terminals.pty.sockets.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            service
                .shutdown
                .run_until_cancelled(forward(socket, session, after))
                .await;
        })
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Frame {
    Rendered {
        seq: u64,
    },
    Input {
        input_id: Uuid,
        data: String,
    },
    Resize {
        request_id: Uuid,
        cols: u16,
        rows: u16,
    },
}

struct Pending {
    seq: u64,
    bytes: usize,
    sent: Instant,
}

async fn forward(mut socket: WebSocket, session: Arc<dyn SocketSession>, mut cursor: u64) {
    let mut sequence = 0u64;
    let mut pending = VecDeque::<Pending>::new();
    let mut ping = tokio::time::interval(Duration::from_secs(10));
    ping.tick().await;
    while session.authorized() {
        if pending
            .front()
            .is_some_and(|item| item.sent.elapsed() > Duration::from_secs(30))
        {
            break;
        }
        let writable =
            pending.len() < 32 && pending.iter().map(|item| item.bytes).sum::<usize>() < 196608;
        let mut finished = false;
        let frame = tokio::select! {
            _ = ping.tick() => Message::Ping(Default::default()),
            state = session.read(cursor, 1000, true), if writable => {
                finished = state["running"] == false;
                if !finished && state["cursor"] == cursor && state["reset"] == false { continue }
                cursor = state["cursor"].as_u64().unwrap();
                sequence += 1;
                let text = json!({"type":"state","seq":sequence,"value":state}).to_string();
                pending.push_back(Pending {seq:sequence, bytes:text.len(), sent:Instant::now()});
                Message::Text(text.into())
            }
            incoming = socket.recv() => {
                let text = match incoming {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                let (id, action, operation) = match serde_json::from_str::<Frame>(&text) {
                    Ok(Frame::Rendered{seq}) if seq > 0 && seq <= sequence => {
                        while pending.front().is_some_and(|item| item.seq <= seq) { pending.pop_front(); }
                        continue;
                    }
                    Ok(Frame::Input{input_id, data}) => (input_id, "input", Operation::Input {input_id, data}),
                    Ok(Frame::Resize{request_id,cols,rows}) if !request_id.is_nil() => (request_id, "resize", Operation::Resize{cols,rows}),
                    _ => break,
                };
                let reply: Value = match session.clone().execute(operation).await {
                    Ok(_) => json!({"type":"ack", "action":action, "id":id}),
                    Err(_) => {
                        finished = true;
                        json!({"type":"error", "message":"终端操作未确认，请核对终端状态"})
                    }
                };
                Message::Text(reply.to_string().into())
            }
        };
        if !session.authorized()
            || !matches!(
                timeout(Duration::from_secs(10), socket.send(frame)).await,
                Ok(Ok(()))
            )
            || finished
        {
            break;
        }
    }
    let _ = timeout(Duration::from_secs(1), socket.send(Message::Close(None))).await;
}
