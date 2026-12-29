pub(crate) mod outlook;

use crate::api::{Shared, error};
use axum::{
    Json,
    extract::{Query, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_codex::accounts::{
    codex_account_model_catalog_projection, readonly_accounts_snapshot, valid_read_only_account_id,
};
use bridge_providers::reset_outlook::Check;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountsQuery {
    entry: Option<String>,
    reset_forecast: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Details {
    id: String,
    section: Section,
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Section {
    Models,
    Usage,
}

async fn current(service: &Shared, query: AccountsQuery) -> Result<Value, Response> {
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| entry != "desktop")
    {
        return Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust 预览当前仅提供本机 Codex 活动身份",
        ));
    }
    let check = match query.reset_forecast.as_deref() {
        None => None,
        Some("1") => Some(Check::Open),
        Some("refresh") => Some(Check::Refresh),
        _ => return Err(error(StatusCode::BAD_REQUEST, "重置动态查询无效")),
    };
    if !service
        .codex_enabled
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "本机 Codex 入口未启用",
        ));
    }
    let mut snapshot = service
        .codex
        .identity_snapshot()
        .await
        .and_then(|identity| readonly_accounts_snapshot(&identity))
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法读取本机 Codex 活动身份",
            )
        })?;
    snapshot["readOnlyReason"] = json!("仅展示活动 Codex 身份，额度支持当前官方 ChatGPT 身份。");
    service.outlook.lock().await.project(&mut snapshot, check);
    Ok(snapshot)
}

pub async fn list(State(service): State<Shared>, Query(query): Query<AccountsQuery>) -> Response {
    match current(&service, query).await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(response) => response,
    }
}

pub async fn details(
    State(service): State<Shared>,
    Query(query): Query<AccountsQuery>,
    input: Result<Json<Details>, JsonRejection>,
) -> Result<Response, Response> {
    let Ok(Json(details)) = input else {
        return Err(error(StatusCode::BAD_REQUEST, "账号详情请求无效"));
    };
    if query.reset_forecast.is_some() || !valid_read_only_account_id(&details.id) {
        return Err(error(StatusCode::BAD_REQUEST, "账号标识无效"));
    }
    let snapshot = current(&service, query).await?;
    if snapshot["activeId"] != details.id {
        return Err(error(StatusCode::CONFLICT, "账号身份已变化，请刷新列表"));
    }
    let result = match details.section {
        Section::Models => {
            let catalog = service.codex.account_model_catalog().await.map_err(|_| {
                error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "无法读取本机 Codex 模型目录",
                )
            })?;
            let verified = current(&service, AccountsQuery::default()).await?;
            if verified["current"] != snapshot["current"] {
                return Err(error(
                    StatusCode::CONFLICT,
                    "Codex 身份在读取模型目录期间发生变化",
                ));
            }
            let mut catalog = json!(catalog);
            catalog["status"] = json!("ready");
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            codex_account_model_catalog_projection(verified, &details.id, catalog, now)
        }
        Section::Usage => {
            if snapshot["current"]["kind"] != "chatgpt" {
                return Err(error(StatusCode::CONFLICT, "当前身份不提供官方额度"));
            }
            service
                .account_usage
                .details(
                    &service.profile.codex_home,
                    snapshot,
                    &details.id,
                    details.refresh,
                    async { Ok(serde_json::to_value(service.codex.quota_snapshot().await?)?) },
                )
                .await
        }
    }
    .map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法读取本机 Codex 账号详情",
        )
    })?;
    if !service
        .codex_enabled
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "本机 Codex 入口未启用",
        ));
    }
    Ok((StatusCode::ACCEPTED, Json(result)).into_response())
}
