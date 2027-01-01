use super::{Action, Directory, Shared, TerminalQuery, error, missing, socket};
use crate::{
    auth::RequestClient,
    terminals::{
        pty::{Operation, SocketSession},
        remote::{Key, alias},
    },
};
use axum::{
    Json,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_domain::terminal::{Action as Native, Directory as NativeDirectory, Reply};
use serde_json::json;
use uuid::Uuid;
pub(in crate::api) mod command;

async fn inspect(
    service: &Shared,
    client: RequestClient,
    owner: &str,
    thread: Uuid,
    host: &str,
    scope: NativeDirectory,
) -> anyhow::Result<bridge_domain::terminal::Info> {
    anyhow::ensure!(crate::terminals::permitted(service, client, owner));
    let registered = alias(service, host).await?;
    let factory = service
        .remote_library_factory
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing terminal helper"))?;
    let mut channel = factory.terminal(&registered, thread).await?;
    let result = channel.request(Native::Inspect { directory: scope }).await;
    let closed = channel.close().await;
    anyhow::ensure!(
        crate::terminals::permitted(service, client, owner)
            && alias(service, host).await? == registered
    );
    closed?;
    let Reply::Info(info) = result? else {
        anyhow::bail!("invalid terminal directory")
    };
    anyhow::ensure!(info.target.thread_id == thread && info.target.validate_for_attach().is_ok());
    Ok(info)
}

fn directory(value: Directory) -> NativeDirectory {
    match value {
        Directory::Home => NativeDirectory::Home,
        Directory::Project => NativeDirectory::Project,
    }
}
fn failed() -> Response {
    error(
        StatusCode::CONFLICT,
        "SSH 终端不可用或执行结果未确认，请核对原主机；不会自动重连",
    )
}

pub(in crate::api) async fn read(
    service: Shared,
    thread: Uuid,
    query: TerminalQuery,
    request: Request,
) -> Response {
    if !crate::workspace::local_access(&service) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let (parts, _) = request.into_parts();
    let Some((owner, login)) = service.auth.session_identity(&parts.headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(&client) = parts.extensions.get::<RequestClient>() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Some(host) = query.host else {
        return failed();
    };
    let Ok(_) = alias(&service, &host).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let upgrade = crate::updates::wants_websocket(&parts.headers);
    let Some(id) = query.id else {
        if upgrade || query.after.is_some() || query.wait_ms.is_some() {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let scope = query.directory.as_deref().unwrap_or("project");
        let native = if scope == "home" {
            NativeDirectory::Home
        } else {
            NativeDirectory::Project
        };
        return match inspect(&service, client, &owner, thread, &host, native).await {
            Ok(info) => Json(json!({"cwd":info.cwd,"shell":info.shell,"host":host,"mode":"pty","directory":scope})).into_response(), _=>failed(),
        };
    };
    if query.directory.is_some() || id.is_nil() || query.after.unwrap_or(0) > 1_000_000_000_000 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let key = Key {
        owner,
        host,
        thread,
        id,
    };
    let Some(session) = service.terminals.remote.get(&key).await else {
        return missing();
    };
    if session.is_command() {
        return missing();
    }
    if upgrade {
        return socket::upgrade(
            service,
            parts,
            session,
            query.after.unwrap_or(0),
            &login.csrf,
        )
        .await;
    }
    let value = session
        .read(
            query.after.unwrap_or(0),
            query.wait_ms.unwrap_or(1000),
            false,
        )
        .await;
    if !session.authorized() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(value).into_response()
}

pub(in crate::api) async fn write(
    service: Shared,
    client: RequestClient,
    owner: String,
    thread: Uuid,
    host: String,
    action: Action,
) -> Response {
    if !crate::terminals::permitted(&service, client, &owner) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let (id, operation) = match action {
        Action::Open {
            id,
            cols,
            rows,
            directory: scope,
        } => {
            let key = Key {
                owner,
                host,
                thread,
                id,
            };
            return match service
                .terminals
                .remote
                .open(&service, client, key, directory(scope), cols, rows)
                .await
            {
                Ok(session) if session.authorized() => {
                    Json(session.read(0, 0, false).await).into_response()
                }
                _ => failed(),
            };
        }
        Action::Close { id } => (id, None),
        Action::Input { id, input_id, data } => (id, Some(Operation::Input { input_id, data })),
        Action::Resize { id, cols, rows } => (id, Some(Operation::Resize { cols, rows })),
        Action::Complete {
            id,
            text,
            selection_start,
        } => (
            id,
            Some(Operation::Complete {
                text,
                selection_start,
            }),
        ),
    };
    let Some(session) = service
        .terminals
        .remote
        .get(&Key {
            owner,
            host,
            thread,
            id,
        })
        .await
    else {
        return missing();
    };
    if session.is_command() {
        return missing();
    }
    let Some(operation) = operation else {
        session.close().await;
        return Json(json!({"closed":true})).into_response();
    };
    match session.clone().execute(operation).await {
        Ok(value) if session.authorized() => Json(value).into_response(),
        _ => failed(),
    }
}
