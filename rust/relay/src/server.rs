//! Headless HTTPS-edge relay. Devices execute tasks; this service only routes.

use crate::admin;
use crate::assets::{
    AssetCatalog, HTML_PREVIEW_SHELL_CSP, HTML_PREVIEW_SHELL_PATH, MERMAID_SHELL_PATH,
    VISUALIZE_SHELL_CSP, VISUALIZE_SHELL_PATH, is_public_renderer_script, maybe_gzip,
    mermaid_shell_csp,
};
use crate::protocol::{
    CLOUD_UPDATES_PATH, MAX_BODY, MAX_FRAME, SESSION_SYNC_HEADER, UPDATES_PATH, content_type,
    decode, download_headers, download_headers_from_json, is_hex_lower, is_session_sync_path,
    origin, origin_host, phone_sync, split_url, sync_gateway, validate,
    validate_discovery_endpoint,
};
use crate::registry::{DeviceRow, PHONE_LIFETIME, PhoneRow, Registry, token};
use crate::stream::{RelayError, RelayResult, WINDOW, unpack};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{
        ConnectInfo, DefaultBodyLimit, Path as AxumPath, Query, Request, State,
        ws::{Message as WsMessage, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;

pub const PHONE_COOKIE: &str = "codex_mobile_session";
const MAX_RELAY_BUFFER: usize = 128 * 1024 * 1024;

pub fn security_headers(origin: &str, scope: &str) -> Vec<(&'static str, String)> {
    let csp = format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src {origin}{scope}{HTML_PREVIEW_SHELL_PATH} {origin}{scope}{MERMAID_SHELL_PATH} {origin}{scope}{VISUALIZE_SHELL_PATH}; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
    );
    vec![
        ("Cache-Control", "no-store".to_owned()),
        ("Referrer-Policy", "no-referrer".to_owned()),
        ("X-Content-Type-Options", "nosniff".to_owned()),
        ("X-Frame-Options", "DENY".to_owned()),
        ("Content-Security-Policy", csp),
    ]
}

pub fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    let slice = if raw.len() > 8192 { &raw[..8192] } else { raw };
    for part in slice.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k == name
        {
            return Some(v.to_owned());
        }
    }
    None
}

pub fn set_cookie_header(
    name: &str,
    value: &str,
    path: &str,
    max_age: i64,
    secure: bool,
) -> String {
    let mut header =
        format!("{name}={value}; HttpOnly; Path={path}; Max-Age={max_age}; SameSite=Strict");
    if secure {
        header.push_str("; Secure");
    }
    header
}

pub fn clear_cookie_header(name: &str, path: &str) -> String {
    format!("{name}=; HttpOnly; Path={path}; Max-Age=0; SameSite=Strict")
}

pub fn parse_control_json(headers: &HeaderMap, body: &Bytes) -> RelayResult<Map<String, Value>> {
    let Some(cl_raw) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
    else {
        return Err(RelayError::value("Invalid control request size"));
    };
    let cl: usize = cl_raw
        .parse()
        .map_err(|_| RelayError::value("Invalid control request size"))?;
    if cl > 4096 || body.len() > 4096 {
        return Err(RelayError::value("Invalid control request size"));
    }
    let parsed: Value =
        serde_json::from_slice(body).map_err(|_| RelayError::value("JSON object required"))?;
    let Value::Object(map) = parsed else {
        return Err(RelayError::value("JSON object required"));
    };
    Ok(map)
}

#[derive(Clone)]
struct DeviceConnection {
    conn_id: u64,
    tx: mpsc::Sender<WsOutgoing>,
    closed: Arc<AtomicBool>,
    protocol_v2: bool,
    sync_gateway: Option<String>,
}

enum WsOutgoing {
    Json(String),
    Close,
}

#[derive(Clone)]
struct DiscoveryRecord {
    endpoints: Vec<String>,
    grants: HashSet<String>,
}

struct PendingResponseHead {
    status: u16,
    body: Vec<u8>,
    mime: String,
    disposition: String,
    headers: BTreeMap<String, String>,
    stream_rx: Option<mpsc::Receiver<StreamItem>>,
    declared_length: Option<u64>,
}

enum StreamItem {
    Chunk(Vec<u8>),
    End,
    Fail,
}

struct PendingRequest {
    device: String,
    phone: String,
    conn_id: u64,
    events: bool,
    stream: bool,
    response_size: usize,
    head_tx: Option<oneshot::Sender<Result<PendingResponseHead, ()>>>,
    stream_tx: Option<mpsc::Sender<StreamItem>>,
    declared_length: Option<u64>,
    received: u64,
    ended: bool,
    failed: bool,
}

struct RuntimeBook {
    devices: HashMap<String, DeviceConnection>,
    discovery: HashMap<String, DiscoveryRecord>,
    pending: HashMap<String, PendingRequest>,
    buffered: usize,
}

pub struct RelayState {
    pub registry: Arc<Registry>,
    pub assets: AssetCatalog,
    origin_value: RwLock<String>,
    host_value: RwLock<String>,
    secure_flag: AtomicBool,
    timeout_ms: AtomicU64,
    next_conn_id: AtomicU64,
    attempts: Mutex<HashMap<String, (Instant, usize)>>,
    book: Mutex<RuntimeBook>,
}

impl RelayState {
    pub fn new(
        directory: impl AsRef<Path>,
        public_origin: &str,
        test_http: bool,
        timeout: Duration,
    ) -> RelayResult<Arc<Self>> {
        let normalized_origin = origin(public_origin, test_http)?;
        let host = origin_host(&normalized_origin);
        let secure = normalized_origin.starts_with("https://");
        let registry = Arc::new(Registry::open(directory)?);
        Ok(Arc::new(Self {
            registry,
            assets: AssetCatalog,
            origin_value: RwLock::new(normalized_origin),
            host_value: RwLock::new(host),
            secure_flag: AtomicBool::new(secure),
            timeout_ms: AtomicU64::new(timeout.as_millis().max(1) as u64),
            next_conn_id: AtomicU64::new(1),
            attempts: Mutex::new(HashMap::new()),
            book: Mutex::new(RuntimeBook {
                devices: HashMap::new(),
                discovery: HashMap::new(),
                pending: HashMap::new(),
                buffered: 0,
            }),
        }))
    }

    pub fn origin(&self) -> String {
        self.origin_value
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn host(&self) -> String {
        self.host_value
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn is_secure(&self) -> bool {
        self.secure_flag.load(Ordering::Acquire)
    }

    pub fn set_secure_for_test(&self, secure: bool) {
        self.secure_flag.store(secure, Ordering::Release);
    }

    pub fn set_public_origin_for_test(&self, public_origin: &str) {
        let trimmed = public_origin.trim_end_matches('/').to_owned();
        let host = origin_host(&trimmed);
        let secure = trimmed.starts_with("https://");
        *self.origin_value.write().unwrap_or_else(|p| p.into_inner()) = trimmed;
        *self.host_value.write().unwrap_or_else(|p| p.into_inner()) = host;
        self.secure_flag.store(secure, Ordering::Release);
    }

    pub fn set_timeout(&self, timeout: Duration) {
        self.timeout_ms
            .store(timeout.as_millis().max(1) as u64, Ordering::Release);
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms.load(Ordering::Acquire))
    }

    pub fn set_protocol_v2_for_test(&self, device_id: &str, v2: bool) {
        let mut book = self.book.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(conn) = book.devices.get_mut(device_id) {
            conn.protocol_v2 = v2;
        }
    }

    pub fn pending_count(&self) -> usize {
        self.book
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pending
            .len()
    }

    pub fn buffered_bytes(&self) -> usize {
        self.book.lock().unwrap_or_else(|p| p.into_inner()).buffered
    }

    pub fn is_device_online(&self, device_id: &str) -> bool {
        self.book
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .devices
            .contains_key(device_id)
    }

    pub fn online_device_ids(&self) -> HashSet<String> {
        self.book
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .devices
            .keys()
            .cloned()
            .collect()
    }

    pub fn same_origin(&self, headers: &HeaderMap) -> RelayResult<()> {
        let supplied = headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if supplied != self.origin() {
            return Err(RelayError::permission("Same-origin request required"));
        }
        Ok(())
    }

    pub fn rate_limit(&self, key: &str) -> Result<(), StatusCode> {
        let now = Instant::now();
        let mut attempts = self.attempts.lock().unwrap_or_else(|p| p.into_inner());
        attempts.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(60));
        let entry = attempts.get(key).copied();
        let (start, count) = entry.unwrap_or((now, 0));
        if count >= 30 || (entry.is_none() && attempts.len() >= 4096) {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        attempts.insert(key.to_owned(), (start, count + 1));
        Ok(())
    }

    pub fn error_response(&self, err: RelayError) -> Response {
        let status = if err.is_permission() {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::BAD_REQUEST
        };
        json_error(status, &err.message)
    }

    pub fn device_auth(&self, headers: &HeaderMap) -> RelayResult<DeviceRow> {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let Some(secret) = auth.strip_prefix("Bearer ") else {
            return Err(RelayError::permission("Device token required"));
        };
        self.registry.device(secret)
    }

    pub fn phone_auth(
        &self,
        method: &Method,
        headers: &HeaderMap,
        scope_device: Option<&str>,
    ) -> RelayResult<(PhoneRow, String)> {
        let raw = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let slice = if raw.len() > 8192 { &raw[..8192] } else { raw };
        let mut matched: Option<(PhoneRow, String)> = None;
        for part in slice.split(';') {
            let trimmed = part.trim();
            let Some((name, secret)) = trimmed.split_once('=') else {
                continue;
            };
            if name != PHONE_COOKIE {
                continue;
            }
            let Ok(candidate) = self.registry.phone(secret) else {
                continue;
            };
            if scope_device.is_none_or(|expected| candidate.device == expected) {
                matched = Some((candidate, secret.to_owned()));
                break;
            }
        }
        let Some((row, token_secret)) = matched else {
            return Err(RelayError::permission(
                "Phone authorization expired or belongs to another computer",
            ));
        };
        if method != Method::GET {
            self.same_origin(headers)?;
            let supplied = headers
                .get("X-CSRF-Token")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let ok: bool = supplied.as_bytes().ct_eq(row.csrf.as_bytes()).into();
            if !ok {
                return Err(RelayError::permission("CSRF validation failed"));
            }
        }
        Ok((row, token_secret))
    }

    pub fn renew_cookie_if_needed(
        &self,
        response: &mut Response,
        scope: &str,
        api_path: &str,
        phone: &PhoneRow,
        phone_token: &str,
    ) {
        let renewed = self.registry.renew_phone(phone).unwrap_or(false);
        if !renewed && !api_path.starts_with("/api/auth") {
            return;
        }
        let cookie_path = format!("{scope}/");
        let cookie = set_cookie_header(
            PHONE_COOKIE,
            phone_token,
            &cookie_path,
            PHONE_LIFETIME,
            self.is_secure(),
        );
        if let Ok(hv) = HeaderValue::from_str(&cookie) {
            response.headers_mut().insert(header::SET_COOKIE, hv);
        }
    }

    pub fn fail_pending(&self, device_id: &str, phone_id: Option<&str>) {
        let mut book = self.book.lock().unwrap_or_else(|p| p.into_inner());
        for item in book.pending.values_mut() {
            if item.device == device_id && phone_id.is_none_or(|pid| item.phone == pid) {
                if let Some(tx) = item.head_tx.take() {
                    let _ = tx.send(Err(()));
                }
                if let Some(stream_tx) = &item.stream_tx {
                    item.failed = true;
                    let _ = stream_tx.try_send(StreamItem::Fail);
                }
            }
        }
    }

    pub async fn close_device_socket(&self, device_id: &str) {
        let conn = {
            let book = self.book.lock().unwrap_or_else(|p| p.into_inner());
            book.devices.get(device_id).cloned()
        };
        if let Some(conn) = conn {
            conn.closed.store(true, Ordering::Release);
            let _ = conn.tx.send(WsOutgoing::Close).await;
        }
    }

    pub async fn close_all_devices(&self) {
        let entries: Vec<(String, DeviceConnection)> = {
            let book = self.book.lock().unwrap_or_else(|p| p.into_inner());
            book.devices
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        for (device_id, conn) in entries {
            self.fail_pending(&device_id, None);
            conn.closed.store(true, Ordering::Release);
            let _ = conn.tx.send(WsOutgoing::Close).await;
        }
    }

    pub async fn maintenance_loop(self: Arc<Self>, shutdown: CancellationToken) {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(5)) => {
                    let ids: Vec<String> = self.online_device_ids().into_iter().collect();
                    for id in ids {
                        if !self.registry.active(&id) {
                            self.fail_pending(&id, None);
                            self.close_device_socket(&id).await;
                        }
                    }
                }
            }
        }
    }
}

fn scope_from_path(path: &str) -> (&str, Option<&str>) {
    if let Some(rest) = path.strip_prefix("/d/")
        && rest.len() >= 32
    {
        let candidate = &rest[..32];
        let after = &rest[32..];
        if is_hex_lower(candidate, 32) && (after.is_empty() || after.starts_with('/')) {
            return (&path[..35], Some(candidate));
        }
    }
    ("", None)
}

fn api_path_from_uri(uri: &Uri, scope: &str) -> String {
    let raw = uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| uri.path());
    raw.strip_prefix(scope).unwrap_or(raw).to_owned()
}

fn has_non_identity_content_encoding(headers: &HeaderMap) -> bool {
    for value in headers.get_all(header::CONTENT_ENCODING) {
        let Ok(raw) = value.to_str() else {
            return true;
        };
        if !raw.trim().eq_ignore_ascii_case("identity") {
            return true;
        }
    }
    false
}

async fn boundary_middleware(
    State(state): State<Arc<RelayState>>,
    request: Request,
    next: Next,
) -> Response {
    let uri = request.uri().clone();
    let method = request.method().clone();
    let headers = request.headers().clone();
    let (scope, _) = scope_from_path(uri.path());
    let scope_owned = scope.to_owned();
    let scoped_path = uri
        .path()
        .strip_prefix(scope)
        .unwrap_or_else(|| uri.path())
        .to_owned();

    let expected_host = state.host();
    let supplied_host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut response = if supplied_host != expected_host {
        json_error(StatusCode::UNAUTHORIZED, "Unrecognized relay host")
    } else if headers
        .get(header::ORIGIN)
        .is_some_and(|orig| orig.to_str().ok() != Some(state.origin().as_str()))
    {
        json_error(StatusCode::UNAUTHORIZED, "Unrecognized origin")
    } else {
        let sec_fetch_dest = headers.get("Sec-Fetch-Dest").and_then(|v| v.to_str().ok());
        let renderer_script =
            is_public_renderer_script(&scoped_path, method.as_str(), sec_fetch_dest);
        let cross_site =
            headers.get("Sec-Fetch-Site").and_then(|v| v.to_str().ok()) == Some("cross-site");
        if cross_site && !renderer_script {
            json_error(StatusCode::UNAUTHORIZED, "Cross-site access denied")
        } else if has_non_identity_content_encoding(&headers) {
            json_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Compressed request bodies are not supported",
            )
        } else {
            next.run(request).await
        }
    };

    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        for (key, value) in security_headers(&state.origin(), &scope_owned) {
            if let (Ok(name), Ok(hv)) = (
                HeaderName::from_bytes(key.as_bytes()),
                HeaderValue::from_str(&value),
            ) && !response.headers().contains_key(&name)
            {
                response.headers_mut().insert(name, hv);
            }
        }
    }
    response
}

pub fn router(state: Arc<RelayState>) -> Router {
    Router::new()
        .merge(admin::routes())
        .route("/health", get(health))
        .route("/relay/register", post(register))
        .route("/relay/device", post(device_action))
        .route("/relay/device/ws", get(device_ws))
        .route("/relay/claim", post(claim_root))
        .route("/relay/claim-status", post(claim_status_root))
        .route("/relay/discover/{device}", get(discover))
        .route("/d/{device}/relay/claim", post(claim_scoped))
        .route("/d/{device}/relay/claim-status", post(claim_status_scoped))
        .route("/d/{device}/api/auth", get(auth_scoped))
        .route("/d/{device}/api/logout", post(logout_scoped))
        .route("/d/{device}/api/{*path}", any(forward_scoped))
        .route("/d/{device}/", get(page_scoped_root))
        .route("/d/{device}/{*path}", get(page_scoped))
        .route("/api/auth", get(auth_root))
        .route("/api/logout", post(logout_root))
        .route("/api/{*path}", any(forward_root))
        .fallback(get(page_root))
        .layer(DefaultBodyLimit::max(MAX_BODY + 1))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            boundary_middleware,
        ))
        .with_state(state)
}

async fn health() -> Response {
    Json(json!({ "ok": true, "service": "codex-bridge-relay" })).into_response()
}

async fn register(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if state.rate_limit(&peer.ip().to_string()).is_err() {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
    }
    let value = match parse_control_json(&headers, &body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    if value.len() != 2 || !value.contains_key("invitation") || !value.contains_key("name") {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Invitation and device name required",
        );
    }
    let Some(invitation) = value.get("invitation").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Invalid token");
    };
    let Some(name) = value.get("name").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Name must contain 1–80 characters");
    };
    match state.registry.register(invitation, name) {
        Ok(registered) => (StatusCode::CREATED, Json(registered)).into_response(),
        Err(err) => state.error_response(err),
    }
}

async fn device_action(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let device = match state.device_auth(&headers) {
        Ok(d) => d,
        Err(err) => return state.error_response(err),
    };
    let value = match parse_control_json(&headers, &body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    let action = value.get("action").and_then(Value::as_str).unwrap_or("");
    match action {
        "status" => {
            let pending = match state.registry.pending(&device.id) {
                Ok(p) => p,
                Err(err) => return state.error_response(err),
            };
            let phones = match state.registry.phones(&device.id) {
                Ok(p) => p,
                Err(err) => return state.error_response(err),
            };
            Json(json!({
                "deviceName": device.name,
                "online": state.is_device_online(&device.id),
                "pending": pending,
                "phones": phones,
            }))
            .into_response()
        }
        "pair" => match state.registry.pair(&device.id) {
            Ok(grant) => {
                let url = format!("{}/d/{}/#pair={}", state.origin(), device.id, grant.token);
                Json(json!({
                    "id": grant.id,
                    "expires": grant.expires,
                    "url": url,
                }))
                .into_response()
            }
            Err(err) => state.error_response(err),
        },
        "approve" => {
            let Some(id) = value.get("id").and_then(Value::as_str) else {
                return json_error(
                    StatusCode::UNAUTHORIZED,
                    "Pairing expired or belongs to another device",
                );
            };
            let Some(approved) = value.get("approved").and_then(Value::as_bool) else {
                return json_error(StatusCode::BAD_REQUEST, "Explicit approval required");
            };
            match state.registry.approve(&device.id, id, approved) {
                Ok(()) => Json(json!({ "ok": true })).into_response(),
                Err(err) => state.error_response(err),
            }
        }
        "revoke-phone" => {
            if let Some(phone_id) = value.get("id").and_then(Value::as_str) {
                if let Err(err) = state.registry.revoke_phone(&device.id, phone_id) {
                    return state.error_response(err);
                }
                state.fail_pending(&device.id, Some(phone_id));
            }
            Json(json!({ "ok": true })).into_response()
        }
        "revoke" => {
            if let Err(err) = state.registry.revoke(&device.id) {
                return state.error_response(err);
            }
            state.fail_pending(&device.id, None);
            state.close_device_socket(&device.id).await;
            Json(json!({ "ok": true })).into_response()
        }
        _ => json_error(StatusCode::BAD_REQUEST, "Unknown device action"),
    }
}

async fn claim_root(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    handle_claim(&state, &peer, &headers, &body)
}

async fn claim_scoped(
    State(state): State<Arc<RelayState>>,
    AxumPath(device): AxumPath<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    handle_claim(&state, &peer, &headers, &body)
}

fn handle_claim(
    state: &RelayState,
    peer: &SocketAddr,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    if let Err(err) = state.same_origin(headers) {
        return state.error_response(err);
    }
    if state.rate_limit(&peer.ip().to_string()).is_err() {
        return json_error(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
    }
    let value = match parse_control_json(headers, body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    let Some(token_val) = value.get("token").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Invalid token");
    };
    let Some(name_val) = value.get("name").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Name must contain 1–80 characters");
    };
    match state.registry.claim(token_val, name_val) {
        Ok(claim) => Json(json!({ "claim": claim })).into_response(),
        Err(err) => state.error_response(err),
    }
}

async fn claim_status_root(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    handle_claim_status(&state, None, &headers, &body)
}

async fn claim_status_scoped(
    State(state): State<Arc<RelayState>>,
    AxumPath(device): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    handle_claim_status(&state, Some(&device), &headers, &body)
}

fn handle_claim_status(
    state: &RelayState,
    scope_device: Option<&str>,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    if let Err(err) = state.same_origin(headers) {
        return state.error_response(err);
    }
    let value = match parse_control_json(headers, body) {
        Ok(v) => v,
        Err(err) => return state.error_response(err),
    };
    let Some(claim_token) = value.get("claim").and_then(Value::as_str) else {
        return json_error(StatusCode::BAD_REQUEST, "Invalid token");
    };
    let (mut result, secret) = match state.registry.consume(claim_token, scope_device) {
        Ok(res) => res,
        Err(err) => return state.error_response(err),
    };
    let scope_prefix = scope_device
        .map(|id| format!("/d/{id}"))
        .unwrap_or_default();
    let base = format!("{scope_prefix}/");
    if let Some(obj) = result.as_object_mut() {
        obj.insert("base".to_owned(), Value::String(base.clone()));
    }
    let mut response = Json(result).into_response();
    if let Some(secret) = secret {
        let cookie = set_cookie_header(
            PHONE_COOKIE,
            &secret,
            &base,
            PHONE_LIFETIME,
            state.is_secure(),
        );
        if let Ok(hv) = HeaderValue::from_str(&cookie) {
            response.headers_mut().insert(header::SET_COOKIE, hv);
        }
    }
    response
}

async fn auth_root(State(state): State<Arc<RelayState>>, uri: Uri, headers: HeaderMap) -> Response {
    handle_auth(&state, None, &uri, &headers)
}

async fn auth_scoped(
    State(state): State<Arc<RelayState>>,
    AxumPath(device): AxumPath<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    handle_auth(&state, Some(&device), &uri, &headers)
}

fn handle_auth(
    state: &RelayState,
    scope_device: Option<&str>,
    uri: &Uri,
    headers: &HeaderMap,
) -> Response {
    let scope_prefix = scope_device
        .map(|id| format!("/d/{id}"))
        .unwrap_or_default();
    let (phone, phone_token) = match state.phone_auth(&Method::GET, headers, scope_device) {
        Ok(pair) => pair,
        Err(err) if err.is_permission() => {
            let identifier = scope_device.unwrap_or("");
            let online = !identifier.is_empty() && state.is_device_online(identifier);
            return Json(json!({
                "authenticated": false,
                "relay": true,
                "passwordRequired": false,
                "passwordless": false,
                "instanceId": format!("relay:{identifier}"),
                "online": online,
            }))
            .into_response();
        }
        Err(err) => return state.error_response(err),
    };

    let (online, sync_gw) = {
        let book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        match book.devices.get(&phone.device) {
            Some(conn) => (true, conn.sync_gateway.clone()),
            None => (false, None),
        }
    };
    let mut payload = json!({
        "authenticated": true,
        "csrf": phone.csrf,
        "relay": true,
        "trustedDevice": true,
        "passwordless": false,
        "instanceId": format!("relay:{}", phone.device),
        "computer": { "name": phone.computer_name },
        "transport": "poll",
        "deviceId": phone.device,
        "online": online,
    });
    if let (Some(gw), Some(obj)) = (sync_gw, payload.as_object_mut()) {
        obj.insert("sessionSync".to_owned(), phone_sync(&gw, &phone.id));
    }
    let mut response = Json(payload).into_response();
    let api_path = api_path_from_uri(uri, &scope_prefix);
    state.renew_cookie_if_needed(
        &mut response,
        &scope_prefix,
        &api_path,
        &phone,
        &phone_token,
    );
    response
}

async fn logout_root(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    handle_logout(&state, None, &headers)
}

async fn logout_scoped(
    State(state): State<Arc<RelayState>>,
    AxumPath(device): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    handle_logout(&state, Some(&device), &headers)
}

fn handle_logout(state: &RelayState, scope_device: Option<&str>, headers: &HeaderMap) -> Response {
    let (phone, _) = match state.phone_auth(&Method::POST, headers, scope_device) {
        Ok(pair) => pair,
        Err(err) => return state.error_response(err),
    };
    if let Err(err) = state.registry.revoke_phone(&phone.device, &phone.id) {
        return state.error_response(err);
    }
    state.fail_pending(&phone.device, Some(&phone.id));
    let scope_prefix = scope_device
        .map(|id| format!("/d/{id}"))
        .unwrap_or_default();
    let mut response = Json(json!({ "ok": true })).into_response();
    let cookie = clear_cookie_header(PHONE_COOKIE, &format!("{scope_prefix}/"));
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, hv);
    }
    response
}

async fn discover(
    State(state): State<Arc<RelayState>>,
    AxumPath(identifier): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if !is_hex_lower(&identifier, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    let supplied = headers
        .get("X-Discovery-Key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if supplied.len() != 64 || !state.registry.active(&identifier) {
        return json_error(StatusCode::UNAUTHORIZED, "Address discovery unavailable");
    }
    let grant_hash = hex::encode(Sha256::digest(supplied.as_bytes()));
    let endpoints = {
        let book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        if !book.devices.contains_key(&identifier) {
            None
        } else {
            book.discovery
                .get(&identifier)
                .filter(|rec| rec.grants.contains(&grant_hash))
                .map(|rec| rec.endpoints.clone())
        }
    };
    let Some(endpoints) = endpoints else {
        return json_error(StatusCode::UNAUTHORIZED, "Address discovery unavailable");
    };
    Json(json!({
        "deviceId": identifier,
        "endpoints": endpoints,
        "relay": format!("{}/d/{identifier}", state.origin()),
    }))
    .into_response()
}

async fn device_ws(
    State(state): State<Arc<RelayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let device = match state.device_auth(&headers) {
        Ok(d) => d,
        Err(err) => return state.error_response(err),
    };
    if headers.contains_key(header::ORIGIN) {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "Device connection cannot originate in a browser",
        );
    }
    {
        let book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        if book.devices.len() >= 200 && !book.devices.contains_key(&device.id) {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Online device limit reached",
            );
        }
    }

    let protocol_v2 = query.get("protocol").map(String::as_str) == Some("2");
    let sync_header = headers
        .get(SESSION_SYNC_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let sync_gw = if protocol_v2 {
        sync_gateway(sync_header)
    } else {
        None
    };

    ws.max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(move |socket| run_device_socket(state, device.id, protocol_v2, sync_gw, socket))
}

async fn run_device_socket(
    state: Arc<RelayState>,
    device_id: String,
    protocol_v2: bool,
    sync_gw: Option<String>,
    socket: WebSocket,
) {
    let conn_id = state.next_conn_id.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::channel::<WsOutgoing>(256);
    let closed = Arc::new(AtomicBool::new(false));
    let conn = DeviceConnection {
        conn_id,
        tx,
        closed: closed.clone(),
        protocol_v2,
        sync_gateway: sync_gw,
    };

    let previous = {
        let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        book.discovery.remove(&device_id);
        book.devices.insert(device_id.clone(), conn)
    };
    if let Some(old) = previous {
        state.fail_pending(&device_id, None);
        old.closed.store(true, Ordering::Release);
        let _ = old.tx.send(WsOutgoing::Close).await;
    }

    let (mut sink, mut stream) = socket.split();
    let closed_writer = closed.clone();
    let writer: JoinHandle<()> = tokio::spawn(async move {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(25));
        heartbeat.tick().await;
        loop {
            tokio::select! {
                maybe_msg = rx.recv() => {
                    match maybe_msg {
                        Some(WsOutgoing::Json(text)) => {
                            if sink.send(WsMessage::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                        Some(WsOutgoing::Close) | None => {
                            let _ = sink.send(WsMessage::Close(None)).await;
                            break;
                        }
                    }
                }
                _ = heartbeat.tick() => {
                    if sink.send(WsMessage::Ping(Bytes::new())).await.is_err() {
                        break;
                    }
                }
            }
        }
        closed_writer.store(true, Ordering::Release);
    });

    while let Some(Ok(message)) = stream.next().await {
        match message {
            WsMessage::Text(text) => {
                if !state.registry.active(&device_id) {
                    break;
                }
                if handle_ws_text(&state, &device_id, conn_id, &text).is_err() {
                    break;
                }
            }
            WsMessage::Binary(bytes) => {
                if !state.registry.active(&device_id) {
                    break;
                }
                if handle_ws_binary(&state, &device_id, conn_id, &bytes).is_err() {
                    break;
                }
            }
            WsMessage::Ping(_) | WsMessage::Pong(_) => continue,
            WsMessage::Close(_) => break,
        }
    }

    closed.store(true, Ordering::Release);
    writer.abort();
    let should_fail = {
        let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        if book
            .devices
            .get(&device_id)
            .is_some_and(|current| current.conn_id == conn_id)
        {
            book.devices.remove(&device_id);
            book.discovery.remove(&device_id);
            true
        } else {
            false
        }
    };
    if should_fail {
        state.fail_pending(&device_id, None);
    }
}

fn handle_ws_binary(
    state: &RelayState,
    device_id: &str,
    conn_id: u64,
    data: &[u8],
) -> RelayResult<()> {
    let (identifier, chunk) = unpack(data)?;
    let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
    let Some(item) = book.pending.get_mut(&identifier) else {
        return Ok(());
    };
    if item.device != device_id || item.conn_id != conn_id || item.stream_tx.is_none() || item.ended
    {
        return Err(RelayError::value("Unexpected download chunk"));
    }
    item.received = item
        .received
        .checked_add(chunk.len() as u64)
        .ok_or_else(|| RelayError::value("Download exceeds declared length"))?;
    if let Some(expected) = item.declared_length
        && item.received > expected
    {
        return Err(RelayError::value("Download exceeds declared length"));
    }
    let tx = item.stream_tx.as_ref().unwrap();
    tx.try_send(StreamItem::Chunk(chunk))
        .map_err(|_| RelayError::value("Stream queue full"))?;
    Ok(())
}

fn parse_strict_json_u64(val: &Value) -> Option<u64> {
    match val {
        Value::Number(num) => num.as_u64(),
        _ => None,
    }
}

fn handle_ws_text(
    state: &RelayState,
    device_id: &str,
    conn_id: u64,
    text: &str,
) -> RelayResult<()> {
    let parsed: Value =
        serde_json::from_str(text).map_err(|_| RelayError::value("Invalid JSON frame"))?;
    let Some(obj) = parsed.as_object() else {
        return Err(RelayError::value("JSON object required"));
    };

    if obj.get("type").and_then(Value::as_str) == Some("discovery") {
        let Some(endpoints_val) = obj.get("endpoints").and_then(Value::as_array) else {
            return Err(RelayError::value("Invalid discovery metadata"));
        };
        let Some(grants_val) = obj.get("grants").and_then(Value::as_array) else {
            return Err(RelayError::value("Invalid discovery metadata"));
        };
        if endpoints_val.len() > 16 || grants_val.len() > 512 {
            return Err(RelayError::value("Invalid discovery metadata"));
        }
        let mut endpoints = Vec::with_capacity(endpoints_val.len());
        for ep in endpoints_val {
            let Some(ep_str) = ep.as_str() else {
                return Err(RelayError::value("Invalid discovery endpoint"));
            };
            validate_discovery_endpoint(ep_str)?;
            endpoints.push(ep_str.to_owned());
        }
        let mut grants = HashSet::with_capacity(grants_val.len());
        for g in grants_val {
            let Some(g_str) = g.as_str() else {
                return Err(RelayError::value("Invalid discovery grant"));
            };
            if !is_hex_lower(g_str, 64) {
                return Err(RelayError::value("Invalid discovery grant"));
            }
            grants.insert(g_str.to_owned());
        }
        let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        if book
            .devices
            .get(device_id)
            .is_some_and(|c| c.conn_id == conn_id)
        {
            book.discovery
                .insert(device_id.to_owned(), DiscoveryRecord { endpoints, grants });
        }
        return Ok(());
    }

    let Some(req_id) = obj.get("id").and_then(Value::as_str) else {
        return Ok(());
    };

    let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
    let current_buffered = book.buffered;
    let Some(item) = book.pending.get_mut(req_id) else {
        return Ok(());
    };
    if item.device != device_id || item.conn_id != conn_id {
        return Ok(());
    }

    let msg_type = obj.get("type").and_then(Value::as_str);
    if msg_type == Some("abort")
        && let Some(stream_tx) = &item.stream_tx
    {
        item.failed = true;
        stream_tx
            .try_send(StreamItem::Fail)
            .map_err(|_| RelayError::value("Stream queue full"))?;
        return Ok(());
    }
    if msg_type == Some("end") {
        if item.stream_tx.is_none()
            || item.ended
            || item
                .declared_length
                .is_some_and(|expected| item.received != expected)
        {
            return Err(RelayError::value("Incomplete download"));
        }
        item.ended = true;
        item.stream_tx
            .as_ref()
            .unwrap()
            .try_send(StreamItem::End)
            .map_err(|_| RelayError::value("Stream queue full"))?;
        return Ok(());
    }

    if item.head_tx.is_none() {
        return Ok(());
    }

    let Some(status_u64) = obj.get("status").and_then(parse_strict_json_u64) else {
        return Err(RelayError::value("Invalid upstream status"));
    };
    if !(200..=599).contains(&status_u64) || (300..400).contains(&status_u64) {
        return Err(RelayError::value("Invalid upstream status"));
    }
    let status = status_u64 as u16;

    let streaming = msg_type == Some("start");
    let mut stream_rx = None;
    let mut declared_length = None;
    if streaming {
        let length_field = obj.get("length");
        let length_is_null = length_field.is_none_or(Value::is_null);
        let events_sse = item.events
            && length_is_null
            && obj.get("contentType").and_then(Value::as_str) == Some("text/event-stream");
        let valid_bounded = length_field
            .and_then(parse_strict_json_u64)
            .filter(|&len| len <= 9_007_199_254_740_991);
        if !item.stream || (!events_sse && valid_bounded.is_none()) {
            return Err(RelayError::value("Invalid download length"));
        }
        declared_length = valid_bounded;
        let (stx, srx) = mpsc::channel(WINDOW + 1);
        item.stream_tx = Some(stx);
        item.declared_length = declared_length;
        item.received = 0;
        stream_rx = Some(srx);
    }

    let body = if streaming {
        Vec::new()
    } else {
        let Some(body_b64) = obj.get("body").and_then(Value::as_str) else {
            return Err(RelayError::value("Invalid frame body"));
        };
        decode(body_b64)?
    };
    let Some(ct_raw) = obj.get("contentType").and_then(Value::as_str) else {
        return Err(RelayError::value("Invalid content type"));
    };
    let mime = content_type(ct_raw)?;

    if current_buffered + body.len() > MAX_RELAY_BUFFER {
        return Err(RelayError::value("Relay response buffer is full"));
    }

    let disposition = match obj.get("disposition") {
        None => String::new(),
        Some(Value::String(s)) if s.len() <= 4096 && !s.contains('\r') && !s.contains('\n') => {
            s.clone()
        }
        _ => return Err(RelayError::value("Invalid download header")),
    };

    let headers = match obj.get("headers") {
        None => BTreeMap::new(),
        Some(val) => download_headers_from_json(val, true)?,
    };

    let body_len = body.len();
    item.response_size = body_len;
    let head_tx = item.head_tx.take().unwrap();
    book.buffered += body_len;
    let _ = head_tx.send(Ok(PendingResponseHead {
        status,
        body,
        mime,
        disposition,
        headers,
        stream_rx,
        declared_length,
    }));
    Ok(())
}

struct PendingGuard {
    state: Arc<RelayState>,
    identifier: String,
    request_size: usize,
    stream: bool,
    conn: DeviceConnection,
    defused: bool,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if self.defused {
            return;
        }
        cleanup_pending(
            &self.state,
            &self.identifier,
            self.request_size,
            self.stream,
            &self.conn,
        );
    }
}

fn cleanup_pending(
    state: &RelayState,
    identifier: &str,
    request_size: usize,
    stream: bool,
    conn: &DeviceConnection,
) {
    let response_size = {
        let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        let resp = book
            .pending
            .remove(identifier)
            .map(|p| p.response_size)
            .unwrap_or(0);
        book.buffered = book.buffered.saturating_sub(request_size + resp);
        resp
    };
    let _ = response_size;
    if stream && !conn.closed.load(Ordering::Acquire) {
        let cancel_payload = json!({ "type": "cancel", "id": identifier }).to_string();
        let tx = conn.tx.clone();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                tx.send(WsOutgoing::Json(cancel_payload)),
            )
            .await;
        });
    }
}

async fn forward_root(State(state): State<Arc<RelayState>>, request: Request) -> Response {
    handle_forward(state, None, request).await
}

async fn forward_scoped(
    State(state): State<Arc<RelayState>>,
    AxumPath((device, _)): AxumPath<(String, String)>,
    request: Request,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    handle_forward(state, Some(device), request).await
}

async fn handle_forward(
    state: Arc<RelayState>,
    scope_device: Option<String>,
    request: Request,
) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let headers = request.headers().clone();
    let scope_prefix = scope_device
        .as_deref()
        .map(|id| format!("/d/{id}"))
        .unwrap_or_default();

    let (phone, phone_token) = match state.phone_auth(&method, &headers, scope_device.as_deref()) {
        Ok(pair) => pair,
        Err(err) => return state.error_response(err),
    };

    let content_length_opt = match headers.get(header::CONTENT_LENGTH) {
        None => None,
        Some(val) => match val.to_str().ok().and_then(|s| s.parse::<usize>().ok()) {
            Some(n) => Some(n),
            None => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "A bounded Content-Length is required",
                );
            }
        },
    };
    let length = content_length_opt.unwrap_or(0);
    let api_path = api_path_from_uri(&uri, &scope_prefix);

    if let Err(err) = validate(method.as_str(), &api_path, length) {
        if err.is_permission() {
            return json_error(StatusCode::FORBIDDEN, &err.message);
        }
        return json_error(StatusCode::BAD_REQUEST, &err.message);
    }

    if headers.contains_key(header::TRANSFER_ENCODING)
        || (method == Method::POST && content_length_opt.is_none())
    {
        return json_error(
            StatusCode::BAD_REQUEST,
            "A bounded Content-Length is required",
        );
    }

    let parsed_api = split_url(&api_path);
    let events = matches!(parsed_api.path, UPDATES_PATH | CLOUD_UPDATES_PATH);

    let (conn, stream_enabled, identifier, head_rx) = {
        let mut book = state.book.lock().unwrap_or_else(|p| p.into_inner());
        let Some(conn) = book.devices.get(&phone.device).cloned() else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": "电脑离线，请保持 Codex 和电脑网关运行。",
                    "code": "device_offline",
                })),
            )
                .into_response();
        };
        if is_session_sync_path(parsed_api.path) && conn.sync_gateway.is_none() {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({
                    "error": "当前电脑网关未提供会话同步。",
                })),
            )
                .into_response();
        }
        let device_pending = book
            .pending
            .values()
            .filter(|p| p.device == phone.device)
            .count();
        if book.pending.len() >= 64 || device_pending >= 12 {
            return json_error(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
        }
        if events {
            let total_events = book.pending.values().filter(|p| p.events).count();
            let device_events = book
                .pending
                .values()
                .filter(|p| p.events && p.device == phone.device)
                .count();
            if total_events >= 24 || device_events >= 6 {
                return json_error(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
            }
        }
        if book.buffered + length > MAX_RELAY_BUFFER {
            return json_error(StatusCode::TOO_MANY_REQUESTS, "Too Many Requests");
        }

        let stream_enabled = (method == Method::GET || events) && conn.protocol_v2;
        if events && !stream_enabled {
            return (
                StatusCode::NOT_IMPLEMENTED,
                Json(json!({ "error": "共享中继暂不支持订阅" })),
            )
                .into_response();
        }

        let identifier = token();
        let (head_tx, head_rx) = oneshot::channel();
        book.buffered += length;
        book.pending.insert(
            identifier.clone(),
            PendingRequest {
                device: phone.device.clone(),
                phone: phone.id.clone(),
                conn_id: conn.conn_id,
                events,
                stream: stream_enabled,
                response_size: 0,
                head_tx: Some(head_tx),
                stream_tx: None,
                declared_length: None,
                received: 0,
                ended: false,
                failed: false,
            },
        );
        (conn, stream_enabled, identifier, head_rx)
    };

    let mut guard = PendingGuard {
        state: state.clone(),
        identifier: identifier.clone(),
        request_size: length,
        stream: stream_enabled,
        conn: conn.clone(),
        defused: false,
    };

    let body_bytes = match axum::body::to_bytes(request.into_body(), MAX_BODY + 1).await {
        Ok(bytes) => bytes,
        Err(_) => return json_error(StatusCode::PAYLOAD_TOO_LARGE, "Request Entity Too Large"),
    };
    if body_bytes.len() > MAX_BODY {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "Request Entity Too Large");
    }

    let raw_ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json");
    let mime = match content_type(raw_ct) {
        Ok(m) => m,
        Err(err) => return state.error_response(err),
    };

    let mut req_dl_headers = BTreeMap::new();
    for (canonical, name) in [("Range", header::RANGE), ("If-Range", header::IF_RANGE)] {
        let values: Vec<&str> = headers
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        if !values.is_empty() {
            req_dl_headers.insert(canonical.to_owned(), values.join(","));
        }
    }
    let validated_req_headers = match download_headers(&req_dl_headers, false) {
        Ok(h) => h,
        Err(err) => return state.error_response(err),
    };

    let active_phones: Vec<String> = state
        .registry
        .phones(&phone.device)
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.id)
        .collect();

    let frame_json = json!({
        "id": identifier,
        "phone": phone.id,
        "method": method.as_str(),
        "phones": active_phones,
        "path": api_path,
        "body": STANDARD.encode(&body_bytes),
        "contentType": mime,
        "headers": validated_req_headers,
        "stream": stream_enabled,
    })
    .to_string();

    let sent = tokio::time::timeout(
        Duration::from_secs(10),
        conn.tx.send(WsOutgoing::Json(frame_json)),
    )
    .await;
    if !matches!(sent, Ok(Ok(()))) || conn.closed.load(Ordering::Acquire) {
        return disconnect_response(&method, events);
    }

    let head = match tokio::time::timeout(state.timeout(), head_rx).await {
        Ok(Ok(Ok(head))) => head,
        _ => return disconnect_response(&method, events),
    };

    // Revocation also applies to a response already in flight.
    if let Err(err) = state.phone_auth(&method, &headers, scope_device.as_deref()) {
        return state.error_response(err);
    }

    let status = StatusCode::from_u16(head.status).unwrap_or(StatusCode::BAD_GATEWAY);

    if let Some(mut stream_rx) = head.stream_rx {
        guard.defused = true;
        let (body_tx, body_rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(2);
        let mut response = Response::builder()
            .status(status)
            .body(Body::from_stream(ReceiverStream::new(body_rx)))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());

        insert_header(&mut response, "Content-Type", &head.mime);
        for (k, v) in &head.headers {
            insert_header(&mut response, k, v);
        }
        if !head.disposition.is_empty() {
            insert_header(&mut response, "Content-Disposition", &head.disposition);
        }
        if let Some(len) = head.declared_length {
            insert_header(&mut response, "Content-Length", &len.to_string());
        } else {
            insert_header(&mut response, "X-Accel-Buffering", "no");
            insert_header(&mut response, "Cache-Control", "no-store");
        }
        for (k, v) in security_headers(&state.origin(), &scope_prefix) {
            if let Ok(name) = HeaderName::from_bytes(k.as_bytes())
                && !response.headers().contains_key(&name)
            {
                insert_header(&mut response, k, &v);
            }
        }
        state.renew_cookie_if_needed(
            &mut response,
            &scope_prefix,
            &api_path,
            &phone,
            &phone_token,
        );

        let state_clone = state.clone();
        let id_clone = identifier.clone();
        let conn_clone = conn.clone();
        let method_clone = method.clone();
        let headers_clone = headers.clone();
        let scope_dev_clone = scope_device.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = body_tx.closed() => break,
                    item = tokio::time::timeout(state_clone.timeout(), stream_rx.recv()) => {
                        match item {
                            Ok(Some(StreamItem::Chunk(chunk))) => {
                                if state_clone
                                    .phone_auth(&method_clone, &headers_clone, scope_dev_clone.as_deref())
                                    .is_err()
                                {
                                    let _ = body_tx
                                        .send(Err(std::io::Error::new(
                                            std::io::ErrorKind::PermissionDenied,
                                            "Phone authorization revoked",
                                        )))
                                        .await;
                                    break;
                                }
                                if body_tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                                    break;
                                }
                                let ack = json!({ "type": "ack", "id": id_clone }).to_string();
                                if tokio::time::timeout(
                                    Duration::from_secs(10),
                                    conn_clone.tx.send(WsOutgoing::Json(ack)),
                                )
                                .await
                                .map(|r| r.is_err())
                                .unwrap_or(true)
                                {
                                    let _ = body_tx
                                        .send(Err(std::io::Error::new(
                                            std::io::ErrorKind::ConnectionAborted,
                                            "Device disconnected",
                                        )))
                                        .await;
                                    break;
                                }
                            }
                            Ok(Some(StreamItem::End)) => {
                                if state_clone
                                    .phone_auth(&method_clone, &headers_clone, scope_dev_clone.as_deref())
                                    .is_err()
                                {
                                    let _ = body_tx
                                        .send(Err(std::io::Error::new(
                                            std::io::ErrorKind::PermissionDenied,
                                            "Phone authorization revoked",
                                        )))
                                        .await;
                                }
                                break;
                            }
                            _ => {
                                let _ = body_tx
                                    .send(Err(std::io::Error::new(
                                        std::io::ErrorKind::ConnectionReset,
                                        "Stream interrupted",
                                    )))
                                    .await;
                                break;
                            }
                        }
                    }
                }
            }
            cleanup_pending(&state_clone, &id_clone, length, stream_enabled, &conn_clone);
        });

        return response;
    }

    let mut response = (status, head.body).into_response();
    insert_header(&mut response, "Content-Type", &head.mime);
    for (k, v) in &head.headers {
        insert_header(&mut response, k, v);
    }
    if !head.disposition.is_empty() {
        insert_header(&mut response, "Content-Disposition", &head.disposition);
    }
    state.renew_cookie_if_needed(
        &mut response,
        &scope_prefix,
        &api_path,
        &phone,
        &phone_token,
    );
    response
}

fn disconnect_response(method: &Method, events: bool) -> Response {
    let unknown = method == Method::POST && !events;
    let status = if unknown {
        StatusCode::GATEWAY_TIMEOUT
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let (error, code) = if unknown {
        (
            "连接中断，操作结果待确认，请先查看状态，勿重复提交。",
            "outcome_unknown",
        )
    } else {
        ("电脑连接中断，请稍后刷新。", "device_offline")
    };
    (status, Json(json!({ "error": error, "code": code }))).into_response()
}

fn insert_header(response: &mut Response, key: &str, value: &str) {
    if let (Ok(name), Ok(hv)) = (
        HeaderName::from_bytes(key.as_bytes()),
        HeaderValue::from_str(value),
    ) {
        response.headers_mut().insert(name, hv);
    }
}

async fn page_scoped_root(
    State(state): State<Arc<RelayState>>,
    AxumPath(device): AxumPath<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    handle_page(&state, Some(&device), "/", &uri, &headers)
}

async fn page_scoped(
    State(state): State<Arc<RelayState>>,
    AxumPath((device, rest)): AxumPath<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !is_hex_lower(&device, 32) {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    let path = format!("/{rest}");
    handle_page(&state, Some(&device), &path, &uri, &headers)
}

async fn page_root(State(state): State<Arc<RelayState>>, uri: Uri, headers: HeaderMap) -> Response {
    handle_page(&state, None, uri.path(), &uri, &headers)
}

fn redirect_found(location: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    insert_header(&mut response, "Location", location);
    response
}

fn handle_page(
    state: &RelayState,
    scope_device: Option<&str>,
    path: &str,
    uri: &Uri,
    headers: &HeaderMap,
) -> Response {
    let scope_prefix = scope_device
        .map(|id| format!("/d/{id}"))
        .unwrap_or_default();
    let has_query = uri.query().is_some_and(|q| !q.is_empty());

    if path == HTML_PREVIEW_SHELL_PATH {
        if has_query {
            return json_error(StatusCode::NOT_FOUND, "Not Found");
        }
        if let Err(err) = state.phone_auth(&Method::GET, headers, scope_device) {
            return state.error_response(err);
        }
        let body = state.assets.html_preview_shell();
        let mut resp = ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response();
        insert_header(&mut resp, "Content-Security-Policy", HTML_PREVIEW_SHELL_CSP);
        insert_header(&mut resp, "X-Frame-Options", "SAMEORIGIN");
        return resp;
    }

    if path == VISUALIZE_SHELL_PATH {
        if has_query {
            return json_error(StatusCode::NOT_FOUND, "Not Found");
        }
        if let Err(err) = state.phone_auth(&Method::GET, headers, scope_device) {
            return state.error_response(err);
        }
        return match state.assets.visualize_shell() {
            Ok(body) => {
                let mut resp =
                    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response();
                insert_header(&mut resp, "Content-Security-Policy", VISUALIZE_SHELL_CSP);
                insert_header(&mut resp, "X-Frame-Options", "SAMEORIGIN");
                resp
            }
            Err(err) => state.error_response(err),
        };
    }

    if path == MERMAID_SHELL_PATH {
        if has_query {
            return json_error(StatusCode::NOT_FOUND, "Not Found");
        }
        if let Err(err) = state.phone_auth(&Method::GET, headers, scope_device) {
            return state.error_response(err);
        }
        return match state.assets.mermaid_shell() {
            Ok(body) => {
                let mut resp =
                    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response();
                let csp = mermaid_shell_csp(&state.origin());
                insert_header(&mut resp, "Content-Security-Policy", &csp);
                insert_header(&mut resp, "X-Frame-Options", "SAMEORIGIN");
                resp
            }
            Err(err) => state.error_response(err),
        };
    }

    if path == "/relay/admin" {
        return redirect_found("/relay/admin/");
    }

    if matches!(path, "/relay/" | "/relay/pair.js" | "/relay/mode.js") {
        let name = match path {
            "/relay/" => "index.html",
            "/relay/pair.js" => "pair.js",
            _ => "mode.js",
        };
        if let Some((bytes, mime)) = state.assets.relay_web_asset(name) {
            return ([(header::CONTENT_TYPE, mime)], bytes).into_response();
        }
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }

    if matches!(path, "/" | "/index.html") {
        if state
            .phone_auth(&Method::GET, headers, scope_device)
            .is_err()
        {
            return redirect_found(&format!("{scope_prefix}/relay/"));
        }
        return match state.assets.workbench_index_html() {
            Ok(html) => {
                ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
            }
            Err(err) => state.error_response(err),
        };
    }

    if let Some((body, mime)) = state.assets.static_asset(path) {
        let etag = format!("\"{}\"", hex::encode(Sha256::digest(&body)));
        if headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            == Some(etag.as_str())
        {
            let mut resp = StatusCode::NOT_MODIFIED.into_response();
            insert_header(&mut resp, "Content-Type", mime);
            insert_header(&mut resp, "ETag", &etag);
            insert_header(
                &mut resp,
                "Cache-Control",
                "public, max-age=0, must-revalidate",
            );
            return resp;
        }
        let accept_enc = headers
            .get(header::ACCEPT_ENCODING)
            .and_then(|v| v.to_str().ok());
        if let Some(compressed) = maybe_gzip(&body, mime, accept_enc) {
            let len = compressed.len().to_string();
            let mut resp = compressed.into_response();
            insert_header(&mut resp, "Content-Type", mime);
            insert_header(&mut resp, "ETag", &etag);
            insert_header(
                &mut resp,
                "Cache-Control",
                "public, max-age=0, must-revalidate",
            );
            insert_header(&mut resp, "Content-Encoding", "gzip");
            insert_header(&mut resp, "Content-Length", &len);
            return resp;
        }
        let len = body.len().to_string();
        let mut resp = body.into_response();
        insert_header(&mut resp, "Content-Type", mime);
        insert_header(&mut resp, "ETag", &etag);
        insert_header(
            &mut resp,
            "Cache-Control",
            "public, max-age=0, must-revalidate",
        );
        insert_header(&mut resp, "Content-Length", &len);
        return resp;
    }

    json_error(StatusCode::NOT_FOUND, "Not Found")
}

pub struct RunningRelay {
    pub state: Arc<RelayState>,
    pub addr: SocketAddr,
    shutdown: CancellationToken,
    server_task: Option<JoinHandle<std::io::Result<()>>>,
    maintenance_task: Option<JoinHandle<()>>,
}

impl RunningRelay {
    pub async fn start(
        directory: impl AsRef<Path>,
        public_origin: &str,
        host: &str,
        port: u16,
        test_http: bool,
        timeout: Duration,
    ) -> anyhow::Result<Self> {
        let state = RelayState::new(directory, public_origin, test_http, timeout)?;
        let listener = TcpListener::bind((host, port)).await?;
        let addr = listener.local_addr()?;
        if test_http && public_origin == "http://127.0.0.1:1" {
            state.set_public_origin_for_test(&format!("http://{addr}"));
        }
        let shutdown = CancellationToken::new();
        let maint = tokio::spawn(state.clone().maintenance_loop(shutdown.clone()));
        let app = router(state.clone());
        let shutdown_srv = shutdown.clone();
        let srv = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown_srv.cancelled_owned())
            .await
        });
        Ok(Self {
            state,
            addr,
            shutdown,
            server_task: Some(srv),
            maintenance_task: Some(maint),
        })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub async fn stop(mut self) {
        self.shutdown.cancel();
        self.state.close_all_devices().await;
        if let Some(maint) = self.maintenance_task.take() {
            let _ = maint.await;
        }
        if let Some(srv) = self.server_task.take() {
            let _ = srv.await;
        }
    }
}

impl Drop for RunningRelay {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}
