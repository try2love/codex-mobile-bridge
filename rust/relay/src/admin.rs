//! Server administration, independent of device and phone authorization.

use crate::registry::{AdminSession, Registry, now_seconds};
use crate::server::{
    RelayState, clear_cookie_header, extract_cookie, json_error, parse_control_json,
    set_cookie_header,
};
use crate::stream::{RelayError, RelayResult};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{ConnectInfo, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use subtle::ConstantTimeEq;

pub const ADMIN_COOKIE: &str = "codex_relay_admin";
pub const ADMIN_PATH: &str = "/relay/admin/";
const ADMIN_MAX_AGE: i64 = 8 * 3600;

pub fn routes() -> Router<Arc<RelayState>> {
    Router::new()
        .route("/relay/admin/", get(admin_page_html))
        .route("/relay/admin/admin.js", get(admin_page_js))
        .route("/relay/admin/session", get(session))
        .route("/relay/admin/login", post(login))
        .route("/relay/admin/logout", post(logout))
        .route("/relay/admin/overview", get(overview))
        .route("/relay/admin/invite", post(invite))
        .route("/relay/admin/revoke", post(revoke))
}

fn authenticate(
    state: &RelayState,
    method: &Method,
    headers: &HeaderMap,
) -> RelayResult<AdminSession> {
    let secret = extract_cookie(headers, ADMIN_COOKIE).unwrap_or_default();
    let session = state.registry.admin_session(&secret)?;
    if method != Method::GET {
        state.same_origin(headers)?;
        let supplied = headers
            .get("X-CSRF-Token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let ok: bool = supplied.as_bytes().ct_eq(session.csrf.as_bytes()).into();
        if !ok {
            return Err(RelayError::permission("CSRF validation failed"));
        }
    }
    Ok(session)
}

async fn admin_page_html(State(state): State<Arc<RelayState>>) -> Response {
    match state.assets.relay_web_asset("admin.html") {
        Some((bytes, mime)) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        None => json_error(StatusCode::NOT_FOUND, "Not Found"),
    }
}

async fn admin_page_js(State(state): State<Arc<RelayState>>) -> Response {
    match state.assets.relay_web_asset("admin.js") {
        Some((bytes, mime)) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        None => json_error(StatusCode::NOT_FOUND, "Not Found"),
    }
}

async fn session(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    match authenticate(&state, &Method::GET, &headers) {
        Ok(session) => Json(json!({
            "authenticated": true,
            "csrf": session.csrf,
        }))
        .into_response(),
        Err(err) if err.is_permission() => {
            let configured = state.registry.admin_configured().unwrap_or(false);
            Json(json!({
                "authenticated": false,
                "configured": configured,
            }))
            .into_response()
        }
        Err(err) => json_error(StatusCode::BAD_REQUEST, &err.message),
    }
}

async fn login(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(err) = state.same_origin(&headers) {
        return state.error_response(err);
    }
    if state.rate_limit(&peer.ip().to_string()).is_err() {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
    }
    let value = match parse_control_json(&headers, &body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    let Some(key) = value.get("key").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Invalid token");
    };
    let (secret, csrf) = match state.registry.admin_login(key) {
        Ok(pair) => pair,
        Err(err) => return state.error_response(err),
    };
    if let Some(previous) = extract_cookie(&headers, ADMIN_COOKIE) {
        let _ = state.registry.admin_logout(&previous);
    }
    let mut response = Json(json!({
        "authenticated": true,
        "csrf": csrf,
    }))
    .into_response();
    let cookie = set_cookie_header(
        ADMIN_COOKIE,
        &secret,
        ADMIN_PATH,
        ADMIN_MAX_AGE,
        state.is_secure(),
    );
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, hv);
    }
    response
}

async fn logout(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    if let Err(err) = authenticate(&state, &Method::POST, &headers) {
        return state.error_response(err);
    }
    let previous = extract_cookie(&headers, ADMIN_COOKIE).unwrap_or_default();
    let _ = state.registry.admin_logout(&previous);
    let mut response = Json(json!({ "ok": true })).into_response();
    let cookie = clear_cookie_header(ADMIN_COOKIE, ADMIN_PATH);
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, hv);
    }
    response
}

async fn overview(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    if let Err(err) = authenticate(&state, &Method::GET, &headers) {
        return state.error_response(err);
    }
    let devices_rows = match state.registry.devices() {
        Ok(rows) => rows,
        Err(err) => return state.error_response(err),
    };
    let invitations = match state.registry.invitations() {
        Ok(rows) => rows,
        Err(err) => return state.error_response(err),
    };
    let online_ids = state.online_device_ids();
    let devices: Vec<Value> = devices_rows
        .into_iter()
        .map(|dev| {
            let online = dev.revoked == 0 && online_ids.contains(&dev.id);
            json!({
                "id": dev.id,
                "owner": dev.owner,
                "name": dev.name,
                "created": dev.created,
                "revoked": dev.revoked,
                "online": online,
            })
        })
        .collect();
    Json(json!({
        "origin": state.origin(),
        "devices": devices,
        "invitations": invitations,
        "now": now_seconds(),
    }))
    .into_response()
}

fn parse_strict_hours(value: Option<&Value>) -> RelayResult<i64> {
    match value {
        None => Ok(24),
        Some(Value::Number(num)) => {
            if num.is_f64() && num.as_i64().is_none() {
                return Err(RelayError::value("Invitation lifetime must be 1–720 hours"));
            }
            num.as_i64()
                .ok_or_else(|| RelayError::value("Invitation lifetime must be 1–720 hours"))
        }
        Some(_) => Err(RelayError::value("Invitation lifetime must be 1–720 hours")),
    }
}

async fn invite(State(state): State<Arc<RelayState>>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(err) = authenticate(&state, &Method::POST, &headers) {
        return state.error_response(err);
    }
    let value = match parse_control_json(&headers, &body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    let Some(owner) = value.get("owner").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Name must contain 1–80 characters");
    };
    let hours = match parse_strict_hours(value.get("hours")) {
        Ok(h) => h,
        Err(err) => return state.error_response(err),
    };
    match state.registry.invite(owner, hours) {
        Ok(grant) => (StatusCode::CREATED, Json(grant)).into_response(),
        Err(err) => state.error_response(err),
    }
}

async fn revoke(State(state): State<Arc<RelayState>>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(err) = authenticate(&state, &Method::POST, &headers) {
        return state.error_response(err);
    }
    let value = match parse_control_json(&headers, &body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    let Some(identifier) = value.get("deviceId").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "设备不存在或已撤销");
    };
    if !state.registry.active(identifier) {
        return json_error(StatusCode::BAD_REQUEST, "设备不存在或已撤销");
    }
    if let Err(err) = state.registry.revoke(identifier) {
        return state.error_response(err);
    }
    state.fail_pending(identifier, None);
    state.close_device_socket(identifier).await;
    Json(json!({ "ok": true })).into_response()
}

#[allow(dead_code)]
fn _registry_type_anchor(_: &Registry) {}
