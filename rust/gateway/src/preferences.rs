use crate::api::{Shared, error};
use axum::{
    Json,
    extract::{RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_storage::{DisplayChange, DisplaySnapshot, DisplayWriteError};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply<'a> {
    gateway_id: String,
    #[serde(flatten)]
    snapshot: &'a DisplaySnapshot,
}

pub async fn read(State(service): State<Shared>, RawQuery(query): RawQuery) -> Response {
    if query.is_some() {
        return error(StatusCode::BAD_REQUEST, "显示设置不接受查询参数");
    }
    let display = service.display.lock().await;
    Json(Reply {
        gateway_id: service.display_id.clone(),
        snapshot: display.snapshot(),
    })
    .into_response()
}

pub async fn write(
    State(service): State<Shared>,
    RawQuery(query): RawQuery,
    input: Result<Json<DisplayChange>, JsonRejection>,
) -> Response {
    if query.is_some() {
        return error(StatusCode::BAD_REQUEST, "显示设置不接受查询参数");
    }
    let change = match input {
        Ok(Json(change)) => change,
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return error(e.status(), "显示设置总大小不能超过 64 KiB");
        }
        Err(_) => return error(StatusCode::BAD_REQUEST, "显示设置请求无效"),
    };
    let mut display = service.display.clone().lock_owned().await;
    // Finish publication under the same lock even if the HTTP client disconnects during fsync.
    tokio::task::spawn_blocking(move || {
        match display.update(change) {
            Ok(true) => service.updates.display_changed(display.snapshot().revision),
            Ok(false) => {}
            Err(DisplayWriteError::Invalid(reason)) => {
                return error(StatusCode::BAD_REQUEST, &reason.to_string());
            }
            Err(DisplayWriteError::Save(reason)) => {
                eprintln!("无法保存显示设置：{reason}");
                return error(StatusCode::SERVICE_UNAVAILABLE, "无法保存显示设置");
            }
        }
        Json(Reply {
            gateway_id: service.display_id.clone(),
            snapshot: display.snapshot(),
        })
        .into_response()
    })
    .await
    .unwrap_or_else(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法保存显示设置"))
}
