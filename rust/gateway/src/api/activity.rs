use super::{Shared, error};
use axum::{
    Json,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActivityHosts {
    #[serde(default)]
    local: Vec<Uuid>,
}

impl ActivityHosts {
    pub(crate) fn validated(self) -> Option<Vec<Uuid>> {
        if self.local.len() > 500 || self.local.iter().any(Uuid::is_nil) {
            return None;
        }
        let mut seen = HashSet::new();
        Some(
            self.local
                .into_iter()
                .filter(|id| seen.insert(*id))
                .collect(),
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ActivityRequest {
    hosts: ActivityHosts,
}

pub(super) async fn read(
    State(service): State<Shared>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    Json(input): Json<ActivityRequest>,
) -> Response {
    let Some(threads) = input.hosts.validated().filter(|_| query.is_none()) else {
        return error(StatusCode::BAD_REQUEST, "会话状态请求无效");
    };
    if !service.codex_enabled.load(Ordering::Acquire) {
        return error(StatusCode::FORBIDDEN, "本机 Codex 接入已停用");
    }
    if threads.is_empty() {
        return Json(json!({"sessions":[]})).into_response();
    }
    let Ok(listed) = service.codex.activity_sessions(threads).await else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "无法读取 Codex 会话索引");
    };
    // A slow live owner must not delay offline rows or hold the session map lock.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    let sessions: Vec<_> = stream::iter(listed).map(|session| {
        let service = &service;
        async move {
            let id = session.id;
            let mut row = json!({"id":id,"host":"local","recency":session.updated_at.saturating_mul(1000),
                "connected":false,"status":"unknown","turnId":null,"turnStatus":null});
            let live = service.live_sessions.read().await.get(&id).cloned();
            if let Some(live) = live
                && tokio::time::Instant::now() < deadline
                && let Ok(Ok(Some(activity))) = tokio::time::timeout_at(deadline, live.activity(&session)).await
                && service.live_sessions.read().await.get(&id).is_some_and(|current| Arc::ptr_eq(current, &live))
            {
                row["connected"] = Value::Bool(true);
                row["status"] = json!(activity.status);
                row["turnId"] = json!(activity.turn_id);
                row["turnStatus"] = json!(activity.turn_status);
            }
            row
        }
    }).buffered(4).collect().await;
    if service.auth.session(&headers).is_none() {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    }
    if !service.codex_enabled.load(Ordering::Acquire) {
        return error(StatusCode::FORBIDDEN, "本机 Codex 接入已停用");
    }
    Json(json!({"sessions":sessions})).into_response()
}
