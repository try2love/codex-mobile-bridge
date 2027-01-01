//! Linux PTYs use the original workspace protocol, with the same login, thread
//! and input receipts on both the polling and WebSocket transports.
pub(super) mod remote;
mod socket;

use super::{RequestClient, Shared, TerminalQuery, error};
use crate::{
    terminals::pty::{Binding, Operation, target},
    updates::wants_websocket,
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_platform::terminal::{Login, executable, login};
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use tokio::task::spawn_blocking;
use uuid::Uuid;

const PROJECT_UNAVAILABLE: &str = "聊天项目目录不可用";
const FORBIDDEN: &str = "没有权限进入终端目录";

fn missing() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"code":"terminal_missing", "error":"终端已关闭或不属于当前登录，请重新打开"})),
    )
        .into_response()
}

fn failure(error_value: anyhow::Error) -> Response {
    let message = error_value.to_string();
    match message.as_str() {
        PROJECT_UNAVAILABLE => (
            StatusCode::CONFLICT,
            Json(json!({"code":"terminal_project_unavailable", "error":PROJECT_UNAVAILABLE})),
        )
            .into_response(),
        FORBIDDEN => error(StatusCode::FORBIDDEN, FORBIDDEN),
        _ => error(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(super) enum Directory {
    #[default]
    Project,
    Home,
}

fn resolve(project: PathBuf, directory: Directory) -> Result<(Login, PathBuf)> {
    let account = login().context("无法核验当前用户的登录 shell")?;
    let root = match directory {
        Directory::Project => {
            ensure!(
                project.is_absolute() && project.is_dir(),
                PROJECT_UNAVAILABLE
            );
            project.canonicalize().context(PROJECT_UNAVAILABLE)?
        }
        Directory::Home => {
            ensure!(
                account.home.is_absolute() && account.home.is_dir(),
                "当前用户的主目录不可用"
            );
            account
                .home
                .canonicalize()
                .context("当前用户的主目录不可用")?
        }
    };
    ensure!(executable(&root), FORBIDDEN);
    Ok((account, root))
}

pub(super) async fn read(
    service: Shared,
    thread: Uuid,
    query: TerminalQuery,
    request: Request,
) -> Response {
    if !crate::workspace::local_access(&service) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(target) = target(&service, thread).await else {
        return error(StatusCode::NOT_FOUND, "Codex 工作区不可用");
    };
    let project = PathBuf::from(target.cwd.as_str());
    let (parts, _) = request.into_parts();
    let Some((owner, login)) = service.auth.session_identity(&parts.headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let upgrade = wants_websocket(&parts.headers);
    let Some(id) = query.id else {
        if upgrade || query.after.is_some() || query.wait_ms.is_some() {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let scope = query.directory.as_deref().unwrap_or("project");
        let directory = if scope == "home" {
            Directory::Home
        } else {
            Directory::Project
        };
        return match spawn_blocking(move || resolve(project, directory)).await {
            Ok(Ok((account, cwd))) => Json(json!({"cwd":cwd,"host":"local","mode":"pty","directory":scope,"shell":account.shell})).into_response(),
            Ok(Err(reason)) => failure(reason),
            Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        };
    };
    let after = query.after.unwrap_or(0);
    if query.directory.is_some() || id.is_nil() || after > 1_000_000_000_000 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(&client) = parts.extensions.get::<RequestClient>() else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let binding = Binding::new(&service, client, owner, target, id);
    let Some(session) = service.terminals.pty.get(&binding) else {
        return missing();
    };
    if upgrade {
        return socket::upgrade(service, parts, session, after, &login.csrf).await;
    }
    let state = session
        .read(after, query.wait_ms.unwrap_or(1000), false)
        .await;
    if !session.authorized() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state).into_response()
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum Action {
    Open {
        id: Uuid,
        cols: u16,
        rows: u16,
        #[serde(default)]
        directory: Directory,
    },
    Close {
        id: Uuid,
    },
    Input {
        id: Uuid,
        input_id: Uuid,
        data: String,
    },
    Resize {
        id: Uuid,
        cols: u16,
        rows: u16,
    },
    Complete {
        id: Uuid,
        text: String,
        selection_start: usize,
    },
}

pub(super) async fn write(
    service: Shared,
    client: RequestClient,
    owner: String,
    thread: Uuid,
    action: Action,
) -> Response {
    if !crate::workspace::local_access(&service) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(target) = target(&service, thread).await else {
        return error(StatusCode::NOT_FOUND, "Codex 工作区不可用");
    };
    let (id, operation) = match action {
        Action::Open {
            id,
            cols,
            rows,
            directory,
        } => {
            let project = PathBuf::from(target.cwd.as_str());
            let binding = Binding::new(&service, client, owner, target, id);
            let manager = Arc::clone(&service.terminals);
            let result = spawn_blocking(move || {
                manager
                    .pty
                    .open(binding, cols, rows, || resolve(project, directory))
            })
            .await;
            return match result {
                Ok(Ok(session)) if session.authorized() => {
                    Json(session.read(0, 0, false).await).into_response()
                }
                Ok(Ok(_)) => StatusCode::UNAUTHORIZED.into_response(),
                Ok(Err(reason)) => failure(reason),
                Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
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
    let binding = Binding::new(&service, client, owner, target, id);
    let Some(session) = service.terminals.pty.get(&binding) else {
        return missing();
    };
    let Some(operation) = operation else {
        session.close().await;
        return Json(json!({"closed":true})).into_response();
    };
    match session.execute(operation).await {
        Ok(value) if session.authorized() => Json(value).into_response(),
        Ok(_) => StatusCode::UNAUTHORIZED.into_response(),
        Err(reason) => failure(reason),
    }
}
