pub(crate) mod outlook;

use crate::api::{Shared, error};
use axum::{
    Json,
    extract::{Query, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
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
pub struct QuotaQuery {
    entry: Option<String>,
    cached: Option<String>,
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

fn require_enabled(service: &Shared) -> Result<(), Response> {
    if !service
        .codex_enabled
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "本机 Codex 入口未启用",
        ));
    }
    Ok(())
}

fn login(service: &Shared, headers: &HeaderMap) -> Result<String, Response> {
    service
        .auth
        .session_owner(headers)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "请登录"))
}

fn confirm_access(service: &Shared, owner: &str) -> Result<(), Response> {
    if !service.auth.active_owner(owner) {
        return Err(error(StatusCode::UNAUTHORIZED, "请登录"));
    }
    require_enabled(service)
}

async fn current(service: &Shared, query: AccountsQuery) -> Result<Value, Response> {
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| entry != "desktop")
    {
        return Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "当前仅提供本机 Codex 活动身份",
        ));
    }
    let check = match query.reset_forecast.as_deref() {
        None => None,
        Some("1") => Some(Check::Open),
        Some("refresh") => Some(Check::Refresh),
        _ => return Err(error(StatusCode::BAD_REQUEST, "重置动态查询无效")),
    };
    require_enabled(service)?;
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

pub async fn list(
    State(service): State<Shared>,
    Query(query): Query<AccountsQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, Response> {
    let owner = login(&service, &headers)?;
    let snapshot = current(&service, query).await?;
    confirm_access(&service, &owner)?;
    Ok(Json(snapshot))
}

async fn usage(
    service: &Shared,
    owner: &str,
    snapshot: Value,
    refresh: bool,
) -> Result<Value, Response> {
    let id = snapshot["activeId"]
        .as_str()
        .filter(|_| snapshot["current"]["kind"] == "chatgpt")
        .ok_or_else(|| error(StatusCode::CONFLICT, "当前身份不提供官方额度"))?
        .to_owned();
    confirm_access(service, owner)?;
    let result = service
        .account_usage
        .details(
            &service.profile.codex_home,
            owner,
            snapshot,
            &id,
            refresh,
            service.codex.quota_snapshot(),
        )
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法读取本机 Codex 额度"))?;
    // A cached read can wait behind another account's in-flight request.
    let verified = service
        .codex
        .verified_identity_snapshot()
        .await
        .and_then(|identity| readonly_accounts_snapshot(&identity))
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法核验当前 Codex 额度身份",
            )
        })?;
    if verified["current"] != result["current"] {
        return Err(error(
            StatusCode::CONFLICT,
            "Codex 身份在读取额度期间发生变化",
        ));
    }
    Ok(result)
}

fn quota_display(snapshot: &Value) -> Value {
    let usage = &snapshot["loginAccount"]["details"]["usage"];
    if usage["status"] != "ready" {
        return json!({"visible":false});
    }
    json!({
        "visible":true,
        "accountKey":usage["accountKey"],
        "updatedAt":usage["updatedAt"],
        "limits":usage["limits"]
    })
}

pub async fn quota(
    State(service): State<Shared>,
    Query(query): Query<QuotaQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, Response> {
    let refresh = match query.cached.as_deref() {
        Some("1") => false,
        None | Some("0") => true,
        _ => return Err(error(StatusCode::BAD_REQUEST, "额度缓存参数无效")),
    };
    let owner = login(&service, &headers)?;
    let mut snapshot = current(
        &service,
        AccountsQuery {
            entry: query.entry,
            reset_forecast: None,
        },
    )
    .await?;
    if snapshot["current"]["kind"] == "chatgpt" {
        snapshot = usage(&service, &owner, snapshot, refresh).await?;
    }
    confirm_access(&service, &owner)?;
    Ok(Json(quota_display(&snapshot)))
}

pub async fn details(
    State(service): State<Shared>,
    Query(query): Query<AccountsQuery>,
    headers: HeaderMap,
    input: Result<Json<Details>, JsonRejection>,
) -> Result<Response, Response> {
    let Ok(Json(details)) = input else {
        return Err(error(StatusCode::BAD_REQUEST, "账号详情请求无效"));
    };
    if query.reset_forecast.is_some() || !valid_read_only_account_id(&details.id) {
        return Err(error(StatusCode::BAD_REQUEST, "账号标识无效"));
    }
    let owner = login(&service, &headers)?;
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
            codex_account_model_catalog_projection(verified, &details.id, catalog, now).map_err(
                |_| {
                    error(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "无法读取本机 Codex 账号详情",
                    )
                },
            )?
        }
        Section::Usage => usage(&service, &owner, snapshot, details.refresh).await?,
    };
    confirm_access(&service, &owner)?;
    Ok((StatusCode::ACCEPTED, Json(result)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_display_only_returns_the_composer_fields() {
        let limits = json!([{"id":"codex","windows":[{"remainingPercent":0.0}]}]);
        let snapshot = json!({
            "activeId":"private-id", "current":{"email":"private@example.invalid"},
            "loginAccount":{"details":{"usage":{
                "status":"ready", "updatedAt":123, "accountKey":"opaque", "limits":limits,
                "planType":"plus", "resetCredits":2
            }}},
            "globalReset":{"enabled":true}
        });
        assert_eq!(
            quota_display(&snapshot),
            json!({
                "visible":true,"accountKey":"opaque","updatedAt":123,"limits":limits
            })
        );
        assert_eq!(
            quota_display(&json!({"loginAccount":null})),
            json!({"visible":false})
        );
    }
}
