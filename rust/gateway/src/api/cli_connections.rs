use super::{Shared, error};
use axum::{
    Json,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_app::cli_release::ReleaseLedger;
use bridge_codex::live::release::Connections;
use bridge_domain::cli_release::Request;
use bridge_providers::ClaudeReleaseRequest;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Selection {
    Codex(Request),
    Claude(ClaudeReleaseRequest),
}

fn authorize(
    service: &Shared,
    headers: &HeaderMap,
    query: Option<String>,
) -> Result<String, Response> {
    if query.is_some() {
        return Err(error(StatusCode::BAD_REQUEST, "不支持指定其他 CLI 来源"));
    }
    if !crate::workspace::local_access(service) && !service.claude_controls.available(service) {
        return Err(forbidden());
    }
    service
        .auth
        .session_owner(headers)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "请先登录"))
}

fn forbidden() -> Response {
    error(StatusCode::FORBIDDEN, "此入口未启用对应的本机 CLI 控制")
}

pub(super) fn claim_codex(
    service: &Shared,
    headers: &HeaderMap,
    live: &bridge_codex::LiveCodexThread,
) {
    if crate::workspace::local_access(service)
        && let Some(login) = service.auth.session_owner(headers)
    {
        live.claim_release(login, |previous| service.auth.active_owner(previous));
    }
}

fn codex(service: &Shared, login: String) -> Connections {
    let gateway = Arc::downgrade(service);
    let updates = service.updates.clone();
    Connections {
        home: service.profile.codex_home.clone(),
        login: Some(login.clone()),
        instance: service.instance,
        sessions: service.live_sessions.clone(),
        ledger: service.receipts.clone(),
        gate: service.resume_lock.clone(),
        authorized: Box::new(move || {
            gateway.upgrade().is_some_and(|service| {
                !service.shutdown.is_cancelled()
                    && crate::workspace::local_access(&service)
                    && service.auth.active_owner(&login)
            })
        }),
        invalidate: Box::new(move |thread| updates.invalidate_session(thread)),
    }
}

async fn claude(
    service: &Shared,
    login: &str,
    request: Option<ClaudeReleaseRequest>,
) -> anyhow::Result<Value> {
    let manager = service.claude_controls.connections(service, login).await;
    let ledger = service.receipts.clone();
    tokio::task::spawn_blocking(move || {
        let scope = manager.scope()?;
        let Some(request) = request else {
            return manager.snapshot(&ledger.history(scope)?);
        };
        let batch = ledger.reserve_release(scope, &request.0, &manager.targets())?;
        Ok(manager.submit(batch, move |item, status| {
            ledger.transition(scope, item, status)
        }))
    })
    .await?
}

pub(super) async fn list(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, Response> {
    let login = authorize(&service, &headers, query)?;
    let unavailable = || error(StatusCode::SERVICE_UNAVAILABLE, "无法读取 CLI 连接");
    let mut snapshot = if crate::workspace::local_access(&service) {
        codex(&service, login.clone())
            .snapshot()
            .await
            .map_err(|_| unavailable())?
    } else {
        json!({"connections":[],"operations":[]})
    };
    if service.claude_controls.available(&service) {
        let mut extra = claude(&service, &login, None)
            .await
            .map_err(|_| unavailable())?;
        for field in ["connections", "operations"] {
            snapshot[field]
                .as_array_mut()
                .ok_or_else(unavailable)?
                .append(extra[field].as_array_mut().ok_or_else(unavailable)?);
        }
    }
    if !service.auth.active_owner(&login) {
        return Err(error(StatusCode::UNAUTHORIZED, "请重新登录"));
    }
    Ok(Json(snapshot).into_response())
}

pub(super) async fn release(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(request): Json<Selection>,
) -> Result<Response, Response> {
    let login = authorize(&service, &headers, query)?;
    let result = match request {
        Selection::Codex(request) if crate::workspace::local_access(&service) => {
            tokio::spawn(codex(&service, login).submit(request))
                .await
                .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "释放结果待核对"))?
        }
        Selection::Claude(request) if service.claude_controls.available(&service) => {
            claude(&service, &login, Some(request)).await
        }
        _ => return Err(forbidden()),
    };
    result
        .map(|receipt| Json(receipt).into_response())
        .map_err(|_| error(StatusCode::CONFLICT, "连接或回执已变化，请刷新后核对"))
}
