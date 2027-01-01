use super::{Shared, TerminalQuery, failed, inspect, missing};
use crate::{
    api::TerminalInput,
    auth::RequestClient,
    terminals::{
        permitted,
        pty::SocketSession,
        remote::{Key, alias},
    },
};
use axum::{
    Json,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_domain::terminal::Directory;
use serde_json::json;
use uuid::Uuid;

fn directory(value: Option<&str>) -> Option<Directory> {
    match value.unwrap_or("project") {
        "project" => Some(Directory::Project),
        "home" => Some(Directory::Home),
        _ => None,
    }
}

pub(in crate::api) async fn read(
    service: Shared,
    thread: Uuid,
    query: TerminalQuery,
    request: Request,
) -> Response {
    if crate::updates::wants_websocket(request.headers()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(owner) = service.auth.session_owner(request.headers()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(&client) = request.extensions().get::<RequestClient>() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if !permitted(&service, client, &owner) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(host) = query.host.as_deref() else {
        return failed();
    };
    if alias(&service, host).await.is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(scope) = directory(query.directory.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let after = query.after.unwrap_or(0);
    if after > 1_000_000_000_000 || query.wait_ms.unwrap_or(0) > 1000 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(id) = query.id else {
        if query.after.is_some() || query.wait_ms.is_some() {
            return StatusCode::BAD_REQUEST.into_response();
        }
        return match inspect(&service, client, &owner, thread, host, scope).await {
            Ok(info) => Json(json!({"cwd":info.cwd,"shell":info.shell,"host":host,"mode":"command","directory":query.directory.as_deref().unwrap_or("project")})).into_response(),
            Err(_) => failed(),
        };
    };
    if id.is_nil() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let key = Key {
        owner,
        host: host.to_owned(),
        thread,
        id,
    };
    let Some(session) = service.terminals.remote.get(&key).await else {
        return missing();
    };
    if !session.is_command() || session.directory() != scope {
        return missing();
    }
    let state = session.read(after, query.wait_ms.unwrap_or(0), false).await;
    if !session.authorized() {
        return StatusCode::FORBIDDEN.into_response();
    }
    Json(state).into_response()
}

pub(in crate::api) async fn write(
    service: Shared,
    client: RequestClient,
    owner: String,
    thread: Uuid,
    host: String,
    query: TerminalQuery,
    input: TerminalInput,
) -> Response {
    if !permitted(&service, client, &owner) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if alias(&service, &host).await.is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if input.id.is_nil()
        || input.after.unwrap_or(0) > 1_000_000_000_000
        || input.wait_ms.unwrap_or(0) > 1000
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if input
        .directory
        .as_ref()
        .zip(query.directory.as_ref())
        .is_some_and(|(a, b)| a != b)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(scope) = directory(input.directory.as_deref().or(query.directory.as_deref())) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let key = Key {
        owner: owner.clone(),
        host,
        thread,
        id: input.id,
    };
    if input.action == "start" {
        let Some(command) = input.command else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if input.after.is_some() || input.wait_ms.is_some() {
            return StatusCode::BAD_REQUEST.into_response();
        }
        return match service
            .terminals
            .remote
            .command(&service, client, key, scope, command)
            .await
        {
            Ok(session) if session.authorized() => {
                Json(session.read(0, 0, false).await).into_response()
            }
            _ => failed(),
        };
    }
    if input.command.is_some() || !matches!(input.action.as_str(), "read" | "stop") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(session) = service.terminals.remote.get(&key).await else {
        return missing();
    };
    if !session.is_command() || session.directory() != scope {
        return missing();
    }
    let state = if input.action == "stop" {
        session.stop_command(input.after.unwrap_or(0)).await
    } else {
        Ok(session
            .read(input.after.unwrap_or(0), input.wait_ms.unwrap_or(0), false)
            .await)
    };
    if !session.authorized() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state {
        Ok(value) => Json(value).into_response(),
        Err(_) => failed(),
    }
}
