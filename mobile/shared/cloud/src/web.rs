use crate::relay::Relay;
use anyhow::Result;
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use http_body_util::{BodyExt, Full, Limited, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Frame, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    sync::{Arc, OnceLock},
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub(super) fn direct_asset(path: &str, origin: &str) -> Response<Body> {
    if let Some((policy, data)) = renderer(path) {
        let mut frame = bytes(200, "text/html; charset=utf-8", Bytes::from_static(data));
        let Ok(value) = policy.replace("{origin}", origin).parse() else {
            return failure(500, "Invalid renderer policy");
        };
        frame.headers_mut().insert("Content-Security-Policy", value);
        return frame;
    }
    let file = if path == "/cmb-cloud-host.js" {
        Some(("application/javascript", include_bytes!("host.js").as_slice()))
    } else { asset(path) };
    match file {
        Some((mime, data)) => bytes(200, mime, Bytes::from_static(data)),
        None => failure(404, "Not found"),
    }
}
pub(super) type Body = UnsyncBoxBody<Bytes, std::io::Error>;
struct View {
    profile: String,
    entry: Entry,
    lease: RelayLease,
    shutdown: CancellationToken,
}
struct SharedRelay {
    relay: Arc<Relay>,
    fingerprint: String,
    generation: uuid::Uuid,
    revoked: CancellationToken,
    workbench: bool,
}
struct RelayLease {
    key: (String, String),
    generation: uuid::Uuid,
    relay: Arc<Relay>,
    revoked: CancellationToken,
}
static RELAYS: OnceLock<Mutex<BTreeMap<(String, String), SharedRelay>>> = OnceLock::new();
fn relays() -> &'static Mutex<BTreeMap<(String, String), SharedRelay>> { RELAYS.get_or_init(|| Mutex::new(BTreeMap::new())) }
pub(crate) async fn prepare_transport(profile: &str, binding: &str, fingerprint: &str, candidate: Arc<Relay>) -> Arc<Relay> {
    let key = (profile.into(), binding.into());
    let retired;
    let relay = {
        let mut pool = relays().lock().await;
        if let Some(shared) = pool.get(&key) {
            if shared.fingerprint == fingerprint { return shared.relay.clone(); }
        }
        retired = pool.remove(&key);
        pool.insert(
            key.clone(),
            SharedRelay {
                relay: candidate.clone(),
                fingerprint: fingerprint.into(),
                generation: uuid::Uuid::new_v4(),
                revoked: CancellationToken::new(),
                workbench: false,
            },
        );
        candidate
    };
    if let Some(retired) = retired { retired.revoked.cancel(); retired.relay.revoke().await; }
    relay
}
async fn acquire(
    profile: String,
    binding: String,
    fingerprint: String,
    candidate: Arc<Relay>,
) -> Result<RelayLease> {
    let relay = prepare_transport(&profile, &binding, &fingerprint, candidate).await;
    let key = (profile, binding);
    let mut pool = relays().lock().await;
    let shared = pool
        .get_mut(&key)
        .filter(|shared| Arc::ptr_eq(&shared.relay, &relay))
        .ok_or(crate::error::BridgeError::Cancelled)?;
    shared.workbench = true;
    Ok(RelayLease {
        key,
        generation: shared.generation,
        relay,
        revoked: shared.revoked.clone(),
    })
}
async fn release(lease: &RelayLease) {
    let retired = {
        let mut pool = relays().lock().await;
        if !pool
            .get(&lease.key)
            .is_some_and(|shared| shared.generation == lease.generation)
        {
            return;
        }
        pool.remove(&lease.key)
    };
    if let Some(retired) = retired { retired.revoked.cancel(); retired.relay.pause().await; }
}
pub(crate) async fn retire_unused_transport(profile: &str, binding: &str, fingerprint: &str) {
    let key = (profile.into(), binding.into());
    let retired = {
        let mut pool = relays().lock().await;
        if pool
            .get(&key)
            .is_some_and(|shared| shared.fingerprint == fingerprint && !shared.workbench)
        {
            pool.remove(&key)
        } else {
            None
        }
    };
    if let Some(retired) = retired { retired.revoked.cancel(); retired.relay.pause().await; }
}
pub(crate) async fn retain_profile_transports(profile: &str, bindings: &BTreeMap<String, String>) {
    let retired = {
        let mut pool = relays().lock().await;
        let keys = pool
            .iter()
            .filter(|(key, shared)| {
                key.0 == profile && bindings.get(&key.1) != Some(&shared.fingerprint)
            })
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        keys.into_iter()
            .filter_map(|key| pool.remove(&key))
            .collect::<Vec<_>>()
    };
    for retired in retired { retired.revoked.cancel(); retired.relay.revoke().await; }
}
async fn close_view(view: View) { view.shutdown.cancel(); release(&view.lease).await; }
static VIEW: OnceLock<Mutex<Option<View>>> = OnceLock::new();
#[cfg(test)]
pub(crate) fn fixture_scope() -> &'static Mutex<()> {
    static SCOPE: OnceLock<Mutex<()>> = OnceLock::new();
    SCOPE.get_or_init(|| Mutex::new(()))
}
struct NotificationView {
    fingerprint: String,
    entry: Entry,
    shutdown: CancellationToken,
}
static NOTIFICATIONS: OnceLock<Mutex<BTreeMap<(String, String), NotificationView>>> =
    OnceLock::new();
fn notifications() -> &'static Mutex<BTreeMap<(String, String), NotificationView>> {
    NOTIFICATIONS.get_or_init(|| Mutex::new(BTreeMap::new()))
}
fn current() -> &'static Mutex<Option<View>> {
    VIEW.get_or_init(|| Mutex::new(None))
}
#[cfg(feature = "speech-packs")]
pub(crate) async fn voice_view(grant: &str) -> Option<(String, CancellationToken)> {
    let current = current().lock().await;
    let view = current.as_ref().filter(|v| v.entry.authority == grant && !v.lease.revoked.is_cancelled())?;
    Some((view.entry.url.split_once("/#")?.0.to_owned(), view.shutdown.clone()))
}
pub(crate) async fn close() {
    if let Some(view) = current().lock().await.take() {
        close_view(view).await;
    }
}
pub(crate) async fn close_profile(profile: &str) {
    retain_notifications(|key| key.0 != profile).await;
    let view = {
        let mut current = current().lock().await;
        if current.as_ref().is_some_and(|view| view.profile == profile) {
            current.take()
        } else {
            None
        }
    };
    if let Some(view) = view {
        close_view(view).await;
    }
    retain_profile_transports(profile, &BTreeMap::new()).await;
}
pub(crate) async fn close_binding(profile: &str, binding: &str) {
    let key = (profile.to_owned(), binding.to_owned());
    retain_notifications(|candidate| candidate != &key).await;
    let view = {
        let mut current = current().lock().await;
        if current.as_ref().is_some_and(|view| view.lease.key == key) {
            current.take()
        } else {
            None
        }
    };
    if let Some(view) = view { close_view(view).await; }
    let retired = relays().lock().await.remove(&key);
    if let Some(retired) = retired { retired.revoked.cancel(); retired.relay.pause().await; }
}
#[derive(Clone)]
pub(crate) struct Entry { pub url: String, pub authority: String }
pub(crate) async fn open(profile: String, binding: String, fingerprint: String, relay: Arc<Relay>, drafts: crate::local_state::Store) -> Result<Entry> {
    let mut current = current().lock().await;
    if let Some(view) = current.as_ref() {
        if view.lease.key == (profile.clone(), binding.clone())
            && Arc::ptr_eq(&view.lease.relay, &relay)
            && !view.shutdown.is_cancelled() && !view.lease.revoked.is_cancelled()
        {
            warm(view);
            return Ok(view.entry.clone());
        }
    }
    if let Some(view) = current.take() { close_view(view).await; }
    let lease = acquire(profile.clone(), binding, fingerprint, relay).await?;
    let (entry, shutdown) =
        match listen(lease.relay.clone(), Some(drafts), lease.revoked.clone()).await {
            Ok(listener) => listener,
            Err(error) => {
                release(&lease).await;
                return Err(error);
            }
        };
    let view = View { profile, entry: entry.clone(), lease, shutdown };
    warm(&view);
    *current = Some(view);
    Ok(entry)
}
fn warm(view: &View) {
    let relay = view.lease.relay.clone();
    let shutdown = view.shutdown.clone();
    let revoked = view.lease.revoked.clone();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => {},
            _ = revoked.cancelled() => {},
            _ = relay.ensure_session() => {},
        }
    });
}
pub(crate) async fn network_changed() {
    crate::relay::reset_api_network();
    // Keep the loopback capability, document and display state. A network change
    // invalidates sockets only; it neither changes authority nor replays writes.
    let current = current().lock().await;
    if let Some(view) = current.as_ref() {
        view.lease.relay.network_changed().await;
        warm(view);
    }
}

pub(crate) async fn notification_source(profile: String, binding: String, fingerprint: String, relay: Arc<Relay>) -> Result<Entry> {
    let key = (profile.clone(), binding.clone());
    let mut sources = notifications().lock().await;
    if let Some(source) = sources.get(&key) {
        if source.fingerprint == fingerprint && !source.shutdown.is_cancelled() {
            return Ok(source.entry.clone());
        }
    }
    if let Some(source) = sources.remove(&key) {
        source.shutdown.cancel();
    }
    let (entry, shutdown) = listen(relay, None, CancellationToken::new()).await?;
    sources.insert(
        key,
        NotificationView {
            fingerprint,
            entry: entry.clone(),
            shutdown,
        },
    );
    Ok(entry)
}
async fn retain_notifications(keep: impl Fn(&(String, String)) -> bool) {
    let removed = {
        let mut sources = notifications().lock().await;
        let keys = sources.keys().filter(|key| !keep(key)).cloned().collect::<Vec<_>>();
        keys.into_iter().filter_map(|key| sources.remove(&key)).collect::<Vec<_>>()
    };
    for source in removed {
        source.shutdown.cancel();
    }
}
pub(crate) async fn retain_notification_sources(keys: &BTreeSet<(String, String)>) {
    retain_notifications(|key| keys.contains(key)).await;
}
async fn listen(
    relay: Arc<Relay>,
    drafts: Option<crate::local_state::Store>,
    revoked: CancellationToken,
) -> Result<(Entry, CancellationToken)> {
    // Workbench and notification listeners use separate grants for proven bindings.
    // A notification listener cannot serve pages, drafts or chat commands.
    let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = socket.local_addr()?.to_string();
    let capability = uuid::Uuid::new_v4().simple().to_string();
    let entry = format!("http://{addr}/#cmb-cloud={capability}");
    let authority = capability.clone();
    let grant = Arc::new((addr, capability, relay, drafts));
    let stop = CancellationToken::new();
    let shutdown = stop.clone();
    tokio::spawn(async move {
        let slots = Arc::new(tokio::sync::Semaphore::new(32));
        loop {
            let Ok((stream, _)) =
                (tokio::select! {_ = stop.cancelled()=>break, _ = revoked.cancelled()=>break, result=socket.accept()=>result})
            else {
                break;
            };
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                continue;
            };
            let grant = grant.clone();
            let stop = stop.clone();
            let revoked = revoked.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let server = http1::Builder::new().serve_connection(
                    TokioIo::new(stream),
                    service_fn(move |req| serve(grant.clone(), req)),
                );
                tokio::select! {_ = stop.cancelled()=>{},_ = revoked.cancelled()=>{},_ = server=>{}}
            });
        }
    });
    Ok((
        Entry {
            url: entry,
            authority,
        },
        shutdown,
    ))
}
pub(super) fn bytes(status: u16, mime: &str, data: Bytes) -> Response<Body> {
    Response::builder().status(status).header("Content-Type",mime).header("Cache-Control","no-store")
        .header("X-Content-Type-Options","nosniff").header("Referrer-Policy","no-referrer")
        .header("Content-Security-Policy","default-src 'self'; script-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'")
        .body(Full::new(data).map_err(|never|match never {}).boxed_unsync()).unwrap()
}
pub(super) fn failure(code: u16, reason: &str) -> Response<Body> {
    bytes(
        code,
        "application/json",
        Bytes::from(serde_json::json!({"error":reason}).to_string()),
    )
}
fn relay_failure(error: crate::error::BridgeError) -> Response<Body> {
    let status = match &error {
        crate::error::BridgeError::Relay(code) if code == "access_denied" => 403,
        crate::error::BridgeError::Unauthenticated => 401,
        crate::error::BridgeError::Http {
            status: status @ (401..=403 | 409 | 429),
            ..
        } => *status,
        _ => 503,
    };
    failure(status, &error.to_string())
}
async fn serve(
    grant: Arc<(String, String, Arc<Relay>, Option<crate::local_state::Store>)>,
    req: Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let (host, cap, relay, drafts) = grant.as_ref();
    let origin = format!("http://{host}");
    if req.headers().get("host").and_then(|v| v.to_str().ok()) != Some(host.as_str())
        || req
            .headers()
            .get("origin")
            .is_some_and(|v| v.to_str().ok() != Some(origin.as_str()))
    {
        return Ok(failure(403, "Invalid origin"));
    }
    let path = req.uri().path();
    if drafts.is_none() && !notification_route(req.method(), path) {
        return Ok(failure(403, "Notification source only"));
    }
    if !path.starts_with("/api/") && path != "/cmb-cloud-state" {
        if req.method() != Method::GET {
            return Ok(failure(405, "Unsupported method"));
        }
        let data = if path == "/cmb-cloud-host.js" {
            Some((
                "application/javascript",
                include_bytes!("host.js").as_slice(),
            ))
        } else {
            asset(path)
        };
        return Ok(match data {
            Some((mime, data)) => bytes(200, mime, Bytes::from_static(data)),
            None => failure(404, "Not found"),
        });
    }
    if req
        .headers()
        .get("X-CMB-Cloud-View")
        .and_then(|v| v.to_str().ok())
        != Some(cap.as_str())
    {
        return Ok(failure(403, "Cloud view required"));
    }
    let method = req.method().clone();
    if !matches!(method, Method::GET | Method::POST) {
        return Ok(failure(405, "Unsupported method"));
    }
    if notification_route(&method, path) && (drafts.is_none() || path != "/api/auth") {
        return Ok(serve_notification(relay, cap, drafts.is_none(), req).await);
    }
    if path == "/cmb-cloud-state" {
        let drafts = drafts.as_ref().unwrap();
        let result = if method == Method::GET {
            drafts.snapshot()
        } else {
            match Limited::new(req.into_body(), crate::local_state::MAX_VALUE + 16384).collect().await {
                Ok(body) => drafts.apply(&body.to_bytes()),
                Err(_) => return Ok(failure(413, "Draft too large")),
            }
        };
        return Ok(match result {
            Ok(value) => bytes(200, "application/json", Bytes::from(value.to_string())),
            Err(_) => failure(503, "Draft storage unavailable"),
        });
    }
    let target = req.uri().path_and_query().unwrap().as_str().to_owned();
    let headers = match crate::transport::download_headers(req.headers()) {
        Ok(headers) => headers,
        Err(_) => return Ok(failure(400, "Invalid download range")),
    };
    let kind = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let body = match Limited::new(req.into_body(), crate::transport::MAX_FILE)
        .collect()
        .await
    {
        Ok(body) => body.to_bytes().to_vec(),
        Err(_) => return Ok(failure(413, "Request too large")),
    };
    let response = match relay.request(method, &target, Some(body), &kind, headers).await {
        Ok(res) => res,
        Err(err) => return Ok(relay_failure(err)),
    };
    let mut reply =
        Response::builder().status(StatusCode::from_u16(response.status().as_u16()).unwrap());
    for (key, val) in response.headers() {
        if matches!(
            key.as_str(),
            "content-type" | "content-length" | "etag" | "accept-ranges" | "content-range" | "content-disposition" | "x-chunk-sha256"
        ) {
            reply = reply.header(key, val);
        }
    }
    let stream = response
        .bytes_stream()
        .map_ok(Frame::data)
        .map(|res| res.map_err(std::io::Error::other));
    Ok(reply
        .header("Cache-Control", "no-store")
        .body(StreamBody::new(stream).boxed_unsync())
        .unwrap())
}

async fn serve_notification(
    relay: &Relay,
    cap: &str,
    notification_only: bool,
    req: Request<Incoming>,
) -> Response<Body> {
    match req.uri().path() {
        "/api/auth" => match relay.notification_auth().await {
            Ok(()) => bytes(
                200,
                "application/json",
                Bytes::from(
                    serde_json::json!({"authenticated":true,"notifications":true,"csrf":cap})
                        .to_string(),
                ),
            ),
            Err(error) => relay_failure(error),
        },
        "/api/updates" => match relay.notification_events().await {
            Err(error) => relay_failure(error),
            Ok((response, network)) => {
                let stream = response
                    .bytes_stream()
                    .take_until(network.cancelled_owned())
                    .map_ok(Frame::data)
                    .map(|res| res.map_err(std::io::Error::other));
                Response::builder()
                    .status(200)
                    .header("Content-Type", "text/event-stream")
                    .header("Cache-Control", "no-store")
                    .body(StreamBody::new(stream).boxed_unsync())
                    .unwrap()
            }
        },
        "/api/mobile/events" => {
            let after = req
                .uri()
                .query()
                .and_then(|query| {
                    url::form_urlencoded::parse(query.as_bytes())
                        .find(|(key, _)| key == "after")
                        .and_then(|(_, value)| value.parse::<u64>().ok())
                })
                .unwrap_or(0);
            match relay.notification_snapshot(None).await {
                Ok(mut value) => {
                    if let Some(events) = value["events"].as_array_mut() {
                        events.retain(|event| {
                            event["sequence"]
                                .as_u64()
                                .is_some_and(|sequence| sequence > after)
                        });
                    }
                    bytes(200, "application/json", Bytes::from(value.to_string()))
                }
                Err(error) => relay_failure(error),
            }
        }
        "/api/mobile/events/read" => {
            if notification_only
                && req
                    .headers()
                    .get("X-CSRF-Token")
                    .and_then(|value| value.to_str().ok())
                    != Some(cap)
            {
                return failure(403, "Invalid notification grant");
            }
            let marker = match Limited::new(req.into_body(), bridge_vnt::notice::MAX_READ)
                .collect()
                .await
            {
                Ok(body) => body.to_bytes(),
                Err(_) => return failure(413, "Request too large"),
            };
            match relay.notification_snapshot(Some(&marker)).await {
                Ok(value) => bytes(200, "application/json", Bytes::from(value.to_string())),
                Err(error) => relay_failure(error),
            }
        }
        _ => failure(403, "Notification source only"),
    }
}

fn notification_route(method: &Method, path: &str) -> bool {
    *method == Method::GET && matches!(path, "/api/auth" | "/api/updates" | "/api/mobile/events")
        || *method == Method::POST && path == "/api/mobile/events/read"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denied_operations_do_not_trigger_the_workbench_network_handoff() {
        use crate::error::BridgeError;
        assert_eq!(relay_failure(BridgeError::Relay("access_denied".into())).status(), StatusCode::FORBIDDEN);
        assert_eq!(relay_failure(BridgeError::Network).status(), StatusCode::SERVICE_UNAVAILABLE);
    }
    #[test]
    fn workbench_bootstraps_before_the_gateway_scripts() {
        let (_, bytes) = asset("/").unwrap();
        let html = std::str::from_utf8(bytes).unwrap();
        assert!(html.find("/cmb-cloud-host.js").unwrap() < html.find("/bootstrap.js").unwrap());
        assert!(asset("/api/auth").is_none());
        assert!(asset("/../gateway-control.json").is_none());
    }
    #[test]
    fn notification_grants_cannot_read_chat_or_execute_commands() {
        for path in ["/api/auth", "/api/updates", "/api/mobile/events"] { assert!(notification_route(&Method::GET, path)); }
        assert!(notification_route(&Method::POST, "/api/mobile/events/read"));
        for path in ["/", "/api/sessions", "/api/sessions/id/detail", "/api/send", "/api/respond", "/cmb-cloud-state", "/api/mobile/events/read/extra"] {
            assert!(!notification_route(&Method::GET,path));
            assert!(!notification_route(&Method::POST,path));
        }
        assert!(!notification_route(&Method::POST,"/api/mobile/events"));
        assert!(!notification_route(&Method::DELETE,"/api/mobile/events/read"));
    }
    #[tokio::test]
    async fn forgetting_a_binding_closes_only_its_workbench_and_notification_grant() {
        let _scope = fixture_scope().lock().await;
        use base64::{Engine, engine::general_purpose::STANDARD};
        use serde_json::json;
        let root = crate::fixture_root().join(format!("forget-view-{}", uuid::Uuid::new_v4()));
        let peer = crate::api::types::RelayConnection { origin: "https://fixture.invalid".into(),
            account_id: uuid::Uuid::new_v4().to_string(), gateway_id: uuid::Uuid::new_v4().to_string(),
            binding_id: uuid::Uuid::new_v4().to_string(), desktop_public_key: STANDARD.encode([9;32]) };
        let raw = json!({"connection":peer,"installation_id":uuid::Uuid::new_v4(),"device_token":"d".repeat(43),
            "control_private":STANDARD.encode([7;32]),"control_public":STANDARD.encode(crate::cloud_crypto::public_key(&[7;32]).unwrap()),
            "preview_private":STANDARD.encode([5;32]),"preview_public":STANDARD.encode(crate::cloud_crypto::public_key(&[5;32]).unwrap()),
            "desktop_preview_public":"","device_name":"Phone","pairing_code":""}).to_string();
        let relay = Arc::new(Relay::new(&peer, &raw).unwrap());
        let target = notification_source("forget-profile".into(), peer.binding_id.clone(), "fixture".into(), relay.clone()).await.unwrap();
        let other_device = notification_source("forget-profile".into(), "other-binding".into(), "fixture".into(), relay.clone()).await.unwrap();
        let other_account = notification_source("other-profile".into(), peer.binding_id.clone(), "fixture".into(), relay.clone()).await.unwrap();
        let view = open("forget-profile".into(), peer.binding_id.clone(), "fixture".into(), relay,
            crate::local_state::Store::open(root.to_str().unwrap(), "forget-profile", &peer).unwrap()).await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        close_binding("other-profile", "absent").await;
        assert_eq!(client.get(format!("{}api/auth", view.url.split('#').next().unwrap())).send().await.unwrap().status(), 403);
        close_binding("forget-profile", &peer.binding_id).await;
        assert!(client.get(view.url.split('#').next().unwrap()).send().await.is_err());
        assert!(client.get(target.url.split('#').next().unwrap()).send().await.is_err());
        assert!(current().lock().await.is_none());
        assert!(!relays().lock().await.contains_key(&("forget-profile".into(), peer.binding_id.clone())));
        for retained in [&other_device, &other_account] {
            assert_eq!(client.get(retained.url.split('#').next().unwrap()).send().await.unwrap().status(), 403);
        }
        close_profile("forget-profile").await; close_profile("other-profile").await;
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn loopback_requires_the_current_view_grant_and_keeps_profile_state_separate() {
        let _scope = fixture_scope().lock().await;
        use base64::{Engine, engine::general_purpose::STANDARD};
        use serde_json::json;
        let root = crate::fixture_root().join(format!("loopback-{}", uuid::Uuid::new_v4()));
        let peer = crate::api::types::RelayConnection { origin: "https://fixture.invalid".into(),
            account_id: uuid::Uuid::new_v4().to_string(), gateway_id: uuid::Uuid::new_v4().to_string(),
            binding_id: uuid::Uuid::new_v4().to_string(), desktop_public_key: STANDARD.encode([9; 32]) };
        let raw = json!({"connection":peer,"installation_id":uuid::Uuid::new_v4(),"device_token":"d".repeat(43),
            "control_private":STANDARD.encode([7;32]),"control_public":STANDARD.encode(crate::cloud_crypto::public_key(&[7;32]).unwrap()),
            "preview_private":STANDARD.encode([5;32]),"preview_public":STANDARD.encode(crate::cloud_crypto::public_key(&[5;32]).unwrap()),
            "desktop_preview_public":"","device_name":"Phone","pairing_code":""}).to_string();
        let relay = Arc::new(Relay::new(&peer, &raw).unwrap());
        close().await; assert!(current().lock().await.is_none());
        let first = open("loopback-fixture".into(), peer.binding_id.clone(), "identity".into(), relay.clone(), crate::local_state::Store::open(root.to_str().unwrap(), "first", &peer).unwrap()).await.unwrap();
        let base = first.url.split('#').next().unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(client.get(format!("{base}api/auth")).send().await.unwrap().status(), 403);
        assert_eq!(client.get(format!("{base}cmb-cloud-state")).header("X-CMB-Cloud-View", "other-view").send().await.unwrap().status(), 403);
        assert_eq!(client.get(format!("{base}cmb-cloud-state")).header("X-CMB-Cloud-View", &first.authority)
            .header("Origin", "https://other.invalid").send().await.unwrap().status(), 403);
        let key = "composer-v1:pending-v2:[\"gateway\",\"codex\",\"account\",\"local\",\"thread\"]";
        assert_eq!(client.post(format!("{base}cmb-cloud-state")).header("X-CMB-Cloud-View", &first.authority)
            .json(&json!({"key":key,"value":"unknown-write"})).send().await.unwrap().status(), 200);
        let notice = notification_source("notification-profile".into(), "binding".into(), "identity".into(), relay.clone()).await.unwrap();
        let notice_base = notice.url.split('#').next().unwrap();
        assert_eq!(notification_source("notification-profile".into(), "binding".into(), "identity".into(), relay.clone()).await.unwrap().url,notice.url);
        assert_eq!(client.get(format!("{notice_base}api/sessions")).header("X-CMB-Cloud-View", &notice.authority).send().await.unwrap().status(),403);
        assert_eq!(client.post(format!("{notice_base}api/send")).header("X-CMB-Cloud-View", &notice.authority).send().await.unwrap().status(),403);
        assert_eq!(client.get(format!("{notice_base}api/mobile/events")).send().await.unwrap().status(),403);
        let other_notice = notification_source("other-notification-profile".into(), "binding".into(), "identity".into(), relay.clone()).await.unwrap();
        let other_notice_base = other_notice.url.split('#').next().unwrap();
        let second = open("other-loopback-fixture".into(), peer.binding_id.clone(), "identity".into(), relay, crate::local_state::Store::open(root.to_str().unwrap(), "second", &peer).unwrap()).await.unwrap();
        let second_base = second.url.split('#').next().unwrap();
        assert!(client.get(base).send().await.is_err());
        assert_eq!(client.get(format!("{second_base}cmb-cloud-state")).header("X-CMB-Cloud-View", &first.authority).send().await.unwrap().status(), 403);
        let snapshot: serde_json::Value = client.get(format!("{second_base}cmb-cloud-state")).header("X-CMB-Cloud-View", &second.authority)
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(snapshot, json!({}));
        assert_eq!(crate::local_state::Store::open(root.to_str().unwrap(), "first", &peer).unwrap().snapshot().unwrap()[key], "unknown-write");
        close_profile("other-loopback-fixture").await;
        assert!(client.get(second_base).send().await.is_err());
        // Returning home closes the workbench only, and revoking one profile
        // leaves other notification grants alive.
        assert_eq!(client.get(format!("{notice_base}api/sessions")).header("X-CMB-Cloud-View", &notice.authority).send().await.unwrap().status(),403);
        close_profile("notification-profile").await;
        assert!(client.get(notice_base).send().await.is_err());
        assert_eq!(client.get(format!("{other_notice_base}api/sessions")).header("X-CMB-Cloud-View", &other_notice.authority).send().await.unwrap().status(),403);
        retain_notification_sources(&BTreeSet::new()).await;
        assert!(client.get(other_notice_base).send().await.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
