use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_relay::http_framing::{request_headers, validate_http_request};
use bridge_relay::protocol::{
    MAX_BODY, SESSION_SYNC_HEADER, download_headers, origin, phone_sync, validate,
};
use bridge_relay::registry::Registry;
use bridge_relay::server::{PHONE_COOKIE, RunningRelay};
use bridge_relay::stream::{CHUNK, WINDOW, frame};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

const THREAD: &str = "11111111-1111-4111-8111-111111111111";

#[test]
fn invitation_consumed_atomically_across_connections() {
    let temp = tempfile::tempdir().unwrap();
    let r = Registry::open(temp.path()).unwrap();
    let secret = r.invite("Alice", 24).unwrap().invitation;
    let dir = Arc::new(temp.path().to_path_buf());
    let mut handles = Vec::new();
    for _ in 0..8 {
        let dir = dir.clone();
        let secret = secret.clone();
        handles.push(std::thread::spawn(move || {
            let reg = Registry::open(&*dir).unwrap();
            reg.register(&secret, "computer").ok()
        }));
    }
    let successes = handles
        .into_iter()
        .filter_map(|h| h.join().unwrap())
        .count();
    assert_eq!(successes, 1);
}

#[test]
fn pair_approval_ownership_replay_and_revocation() {
    let temp = tempfile::tempdir().unwrap();
    let r = Registry::open(temp.path()).unwrap();
    let a = r
        .register(&r.invite("Alice", 24).unwrap().invitation, "Alice computer")
        .unwrap();
    let b = r
        .register(&r.invite("Bob", 24).unwrap().invitation, "Bob computer")
        .unwrap();

    let pair = r.pair(&a.device_id).unwrap();
    let claim = r.claim(&pair.token, "phone").unwrap();
    assert_eq!(
        r.consume(&claim, None).unwrap(),
        (json!({ "state": "pending" }), None)
    );
    assert!(r.approve(&b.device_id, &pair.id, true).is_err());
    assert!(r.claim(&pair.token, "another").is_err());

    r.approve(&a.device_id, &pair.id, true).unwrap();
    let (res, secret_opt) = r.consume(&claim, None).unwrap();
    assert_eq!(res["state"], json!("approved"));
    let secret = secret_opt.unwrap();
    assert_eq!(
        r.consume(&claim, None).unwrap(),
        (json!({ "state": "used" }), None)
    );

    let phone = r.phone(&secret).unwrap();
    r.revoke_phone(&b.device_id, &phone.id).unwrap();
    assert_eq!(r.phone(&secret).unwrap().device, a.device_id);
    r.revoke_phone(&a.device_id, &phone.id).unwrap();
    assert!(r.phone(&secret).is_err());
}

#[test]
fn protocol_routes_desktop_boundaries_and_cloud_http_framing_separation() {
    for provider in ["claude", "deepseek"] {
        let root = format!("/api/desktop-sessions/{provider}/");
        for (method, action) in [
            ("GET", "account".to_owned()),
            ("GET", "access".to_owned()),
            ("POST", "access".to_owned()),
            ("POST", "uploads".to_owned()),
            ("GET", format!("uploads/{THREAD}/preview")),
            ("POST", format!("uploads/{THREAD}/thumb")),
            ("GET", "list".to_owned()),
            ("GET", "detail".to_owned()),
            ("GET", "catalog".to_owned()),
            ("GET", "projects".to_owned()),
            ("POST", "create".to_owned()),
            ("POST", "send".to_owned()),
            ("POST", "respond".to_owned()),
            ("POST", "settings".to_owned()),
            ("POST", "stop".to_owned()),
            ("GET", "workspace/download".to_owned()),
            ("POST", "workspace/upload".to_owned()),
            ("GET", "workspace/git-status".to_owned()),
            ("POST", "workspace/git-action".to_owned()),
            ("GET", "terminal".to_owned()),
            ("POST", "terminal".to_owned()),
        ] {
            validate(
                method,
                &format!("{root}{action}?sessionId=native"),
                if method == "POST" { 2 } else { 0 },
            )
            .unwrap();
        }
        for (method, action) in [
            ("POST", "account"),
            ("GET", "uploads"),
            ("GET", "install"),
            ("POST", "install"),
            ("POST", "eval"),
            ("GET", "events"),
            ("GET", "send"),
        ] {
            assert!(
                validate(method, &format!("{root}{action}"), 0)
                    .unwrap_err()
                    .is_permission()
            );
        }
    }

    for method in ["GET", "POST"] {
        let size = if method == "POST" { 2 } else { 0 };
        validate(method, &format!("/api/sessions/{THREAD}/delivery"), size).unwrap();
        for provider in ["claude", "deepseek", "antigravity"] {
            validate(
                method,
                &format!("/api/desktop-sessions/{provider}/delivery"),
                size,
            )
            .unwrap();
        }
        assert!(
            validate(method, "/api/desktop-sessions/zcode/delivery", size)
                .unwrap_err()
                .is_permission()
        );
    }

    validate("GET", "/api/sessions/diagnostics", 0).unwrap();
    validate(
        "GET",
        &format!("/api/sessions/diagnostics?thread={THREAD}"),
        0,
    )
    .unwrap();
    assert!(
        validate("POST", "/api/sessions/diagnostics", 2)
            .unwrap_err()
            .is_permission()
    );
    assert!(
        validate("GET", "/api/sessions/diagnostics?thread=bad", 0)
            .unwrap_err()
            .is_permission()
    );
    assert!(
        validate(
            "GET",
            &format!("/api/sessions/diagnostics?thread={THREAD}&extra=1"),
            0
        )
        .unwrap_err()
        .is_permission()
    );

    for (method, action) in [
        ("GET", "create-models"),
        ("GET", "tasks"),
        ("GET", "organization"),
        ("POST", "organization"),
        ("POST", "resume"),
        ("POST", "compact"),
        ("POST", "goal"),
        ("POST", "queue-action"),
        ("POST", "revert"),
        ("POST", "fork"),
        ("POST", "rename"),
        ("POST", "stop-task"),
    ] {
        validate(
            method,
            &format!("/api/desktop-sessions/antigravity/{action}"),
            if method == "POST" { 2 } else { 0 },
        )
        .unwrap();
    }
    assert!(
        validate("POST", "/api/desktop-sessions/antigravity/work-mode", 2)
            .unwrap_err()
            .is_permission()
    );

    validate("GET", "/api/display-preferences", 0).unwrap();
    validate("POST", "/api/display-preferences", 20).unwrap();
    assert!(validate("GET", "/api/display-preferences?", 0).is_err());
    assert!(validate("PUT", "/api/display-preferences", 2).is_err());
    assert!(validate("GET", "/api/display-preferences", 1).is_err());
    assert!(validate("POST", "/api/sessions", MAX_BODY + 1).is_err());
    assert!(origin("http://example.com", false).is_err());
    assert_eq!(
        origin("https://relay.example.com/", false).unwrap(),
        "https://relay.example.com"
    );

    // Cloud HTTP framing remains general-purpose while shared relay rejects unlisted routes.
    validate_http_request("PATCH", "/api/accounts", 2).unwrap();
    assert!(
        !validate("PATCH", "/api/accounts", 2)
            .unwrap_err()
            .is_permission()
    );
    validate_http_request("POST", "/api/accounts", 2).unwrap();
    assert!(
        validate("POST", "/api/accounts", 2)
            .unwrap_err()
            .is_permission()
    );

    let mut hdrs = BTreeMap::new();
    hdrs.insert("Range".to_owned(), "bytes=4194304-8388607".to_owned());
    hdrs.insert("If-Range".to_owned(), "\"snapshot\"".to_owned());
    assert_eq!(request_headers("GET", &hdrs).unwrap(), hdrs);
    assert!(request_headers("POST", &hdrs).is_err());

    let mut weak = hdrs.clone();
    weak.insert("If-Range".to_owned(), "W/\"weak\"".to_owned());
    assert!(request_headers("GET", &weak).is_err());

    let mut bad_dl = BTreeMap::new();
    bad_dl.insert("Cookie".to_owned(), "secret".to_owned());
    assert!(download_headers(&bad_dl, false).is_err());
}

struct RelayHarness {
    _temp: tempfile::TempDir,
    relay: RunningRelay,
    client: Client,
    url: String,
}

impl RelayHarness {
    async fn start(timeout: Duration) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let relay = RunningRelay::start(
            temp.path().join("relay"),
            "http://127.0.0.1:1",
            "127.0.0.1",
            0,
            true,
            timeout,
        )
        .await
        .unwrap();
        let url = relay.url();
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .build()
            .unwrap();
        Self {
            _temp: temp,
            relay,
            client,
            url,
        }
    }

    async fn register_device(&self, name: &str) -> (String, String, String) {
        let inv = self
            .relay
            .state
            .registry
            .invite(name, 24)
            .unwrap()
            .invitation;
        let resp = self
            .client
            .post(format!("{}/relay/register", self.url))
            .json(&json!({ "invitation": inv, "name": name }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let body: Value = resp.json().await.unwrap();
        (
            body["deviceId"].as_str().unwrap().to_owned(),
            body["deviceToken"].as_str().unwrap().to_owned(),
            body["deviceName"].as_str().unwrap().to_owned(),
        )
    }

    async fn device_action(&self, device_token: &str, payload: Value) -> reqwest::Response {
        self.client
            .post(format!("{}/relay/device", self.url))
            .header("Authorization", format!("Bearer {device_token}"))
            .json(&payload)
            .send()
            .await
            .unwrap()
    }

    async fn pair_phone(&self, device_token: &str, scope_device: Option<&str>) -> (String, String) {
        let pair_json: Value = self
            .device_action(device_token, json!({ "action": "pair" }))
            .await
            .json()
            .await
            .unwrap();
        let pair_url = pair_json["url"].as_str().unwrap();
        let pair_token = pair_url.split("#pair=").nth(1).unwrap();
        let prefix = scope_device
            .map(|id| format!("/d/{id}"))
            .unwrap_or_default();

        let claim_resp: Value = self
            .client
            .post(format!("{}{prefix}/relay/claim", self.url))
            .header("Origin", &self.url)
            .json(&json!({ "token": pair_token, "name": "Phone" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let claim = claim_resp["claim"].as_str().unwrap();

        let approve_resp = self
            .device_action(
                device_token,
                json!({
                    "action": "approve",
                    "id": pair_json["id"],
                    "approved": true
                }),
            )
            .await;
        assert_eq!(approve_resp.status(), StatusCode::OK);

        let status_resp = self
            .client
            .post(format!("{}{prefix}/relay/claim-status", self.url))
            .header("Origin", &self.url)
            .json(&json!({ "claim": claim }))
            .send()
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let set_cookie = status_resp
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains(&format!("Path={prefix}/")));
        let cookie_pair = set_cookie.split(';').next().unwrap().to_owned();
        let body: Value = status_resp.json().await.unwrap();
        assert_eq!(body["base"], json!(format!("{prefix}/")));
        let csrf = body["csrf"].as_str().unwrap().to_owned();
        (cookie_pair, csrf)
    }

    async fn connect_ws(
        &self,
        device_token: &str,
        protocol_v2: bool,
        sync_gw: Option<&str>,
    ) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>
    {
        let qs = if protocol_v2 { "?protocol=2" } else { "" };
        let ws_url = format!("ws://{}/relay/device/ws{qs}", self.relay.addr);
        let mut req = ws_url.into_client_request().unwrap();
        req.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {device_token}")).unwrap(),
        );
        if let Some(gw) = sync_gw {
            req.headers_mut().insert(
                SESSION_SYNC_HEADER,
                HeaderValue::from_str(&format!("1.{gw}")).unwrap(),
            );
        }
        let (ws, _) = connect_async(req).await.unwrap();
        ws
    }

    async fn stop(self) {
        self.relay.stop().await;
    }
}

#[tokio::test]
async fn wrong_device_cannot_supply_response_and_disconnect_write_is_unknown() {
    let h = RelayHarness::start(Duration::from_millis(400)).await;
    let (_, tok_a, _) = h.register_device("Alice").await;
    let (_, tok_b, _) = h.register_device("Bob").await;
    let mut wa = h.connect_ws(&tok_a, true, None).await;
    let mut wb = h.connect_ws(&tok_b, true, None).await;
    let (cookie_a, csrf_a) = h.pair_phone(&tok_a, None).await;

    let client = h.client.clone();
    let url = h.url.clone();
    let cookie_clone = cookie_a.clone();
    let get_task = tokio::spawn(async move {
        client
            .get(format!("{url}/api/sessions"))
            .header("Cookie", cookie_clone)
            .send()
            .await
            .unwrap()
    });

    let WsMsg::Text(text) = wa.next().await.unwrap().unwrap() else {
        panic!("expected text frame");
    };
    let req_msg: Value = serde_json::from_str(&text).unwrap();
    let req_id = req_msg["id"].as_str().unwrap();

    wb.send(WsMsg::Text(
        json!({
            "id": req_id,
            "status": 200,
            "body": STANDARD.encode(br#"{"device":"Bob"}"#),
            "contentType": "application/json"
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();

    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(!get_task.is_finished());

    wa.send(WsMsg::Text(
        json!({
            "id": req_id,
            "status": 200,
            "body": STANDARD.encode(br#"{"device":"Alice"}"#),
            "contentType": "application/json"
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();

    let resp = get_task.await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: Value = resp.json().await.unwrap();
    assert_eq!(data["device"], json!("Alice"));

    // Disconnect during POST must return 504 outcome_unknown and never replay on reconnect.
    let get_id = req_id.to_owned();
    let ws_closer = tokio::spawn(async move {
        // The completed GET may still have a cancel frame in the writer queue.
        // Disconnect only once this device has actually received the write.
        loop {
            let WsMsg::Text(text) = wa.next().await.unwrap().unwrap() else {
                panic!("expected a relay request or cancellation");
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["type"] == "cancel" {
                assert_eq!(frame["id"], get_id);
                continue;
            }
            assert_eq!(frame["method"], "POST");
            assert_eq!(frame["path"], "/api/sessions");
            assert_ne!(frame["id"], get_id);
            wa.close(None).await.unwrap();
            break;
        }
    });

    let post_resp = h
        .client
        .post(format!("{}/api/sessions", h.url))
        .header("Cookie", cookie_a)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", csrf_a)
        .json(&json!({ "id": "same" }))
        .send()
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), ws_closer)
        .await
        .expect("device did not receive POST")
        .unwrap();
    assert_eq!(post_resp.status(), StatusCode::GATEWAY_TIMEOUT);
    let post_json: Value = post_resp.json().await.unwrap();
    assert_eq!(post_json["code"], json!("outcome_unknown"));
    assert_eq!(h.relay.state.pending_count(), 0);
    assert_eq!(h.relay.state.buffered_bytes(), 0);

    let mut wa2 = h.connect_ws(&tok_a, true, None).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(60), wa2.next())
            .await
            .is_err()
    );

    h.stop().await;
}

#[tokio::test]
async fn compressed_requests_rejected_and_scoped_cookies_isolated() {
    let h = RelayHarness::start(Duration::from_secs(2)).await;
    let (id_a, tok_a, name_a) = h.register_device("ComputerA").await;
    let (_id_b, tok_b, _) = h.register_device("ComputerB").await;
    let gw_id = "abcdef0123456789abcdef0123456789";
    let _wa = h.connect_ws(&tok_a, true, Some(gw_id)).await;
    let _wb = h.connect_ws(&tok_b, false, None).await;

    let (scoped_cookie_a, csrf_a) = h.pair_phone(&tok_a, Some(&id_a)).await;
    let (legacy_cookie_b, _) = h.pair_phone(&tok_b, None).await;

    // Non-identity Content-Encoding rejected with 415 before parsing or budget use.
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(
        json!({ "id": "compressed", "padding": "x".repeat(8192) })
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let gz_bytes = gz.finish().unwrap();

    let gz_resp = h
        .client
        .post(format!("{}/d/{id_a}/api/sessions", h.url))
        .header("Cookie", &scoped_cookie_a)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &csrf_a)
        .header("Content-Type", "application/json")
        .header("Content-Encoding", "gzip")
        .body(gz_bytes)
        .send()
        .await
        .unwrap();
    assert_eq!(gz_resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(h.relay.state.buffered_bytes(), 0);

    // Combined legacy root cookie for B + scoped cookie for A must select A on /d/<id_a>/.
    let combined_cookie = format!("{legacy_cookie_b}; {scoped_cookie_a}");
    let auth_resp: Value = h
        .client
        .get(format!("{}/d/{id_a}/api/auth", h.url))
        .header("Cookie", &combined_cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(auth_resp["authenticated"], json!(true));
    assert_eq!(auth_resp["deviceId"], json!(id_a));
    assert_eq!(auth_resp["computer"]["name"], json!(name_a));
    let phone_rows = h.relay.state.registry.phones(&id_a).unwrap();
    assert_eq!(
        auth_resp["sessionSync"],
        phone_sync(gw_id, &phone_rows[0].id)
    );

    // Legacy root cookie for B alone must be rejected on /d/<id_a>/.
    let wrong_device = h
        .client
        .get(format!("{}/d/{id_a}/api/sessions", h.url))
        .header("Cookie", &legacy_cookie_b)
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_device.status(), StatusCode::UNAUTHORIZED);

    // Capability denial returns 403 without invalidating login; protocol v1 events returns 501; missing sync returns 404.
    let denied_mgmt = h
        .client
        .get(format!("{}/d/{id_a}/api/accounts", h.url))
        .header("Cookie", &scoped_cookie_a)
        .send()
        .await
        .unwrap();
    assert_eq!(denied_mgmt.status(), StatusCode::FORBIDDEN);

    let v1_updates = h
        .client
        .get(format!("{}/api/updates", h.url))
        .header("Cookie", &legacy_cookie_b)
        .send()
        .await
        .unwrap();
    assert_eq!(v1_updates.status(), StatusCode::NOT_IMPLEMENTED);

    let no_sync = h
        .client
        .get(format!("{}/api/session-transfers", h.url))
        .header("Cookie", &legacy_cookie_b)
        .send()
        .await
        .unwrap();
    assert_eq!(no_sync.status(), StatusCode::NOT_FOUND);

    h.stop().await;
}

#[tokio::test]
async fn streaming_download_credit_ack_discovery_and_static_assets() {
    let h = RelayHarness::start(Duration::from_secs(3)).await;
    let (dev_id, dev_tok, _) = h.register_device("Streamer").await;
    let mut ws = h.connect_ws(&dev_tok, true, None).await;
    let (cookie, _) = h.pair_phone(&dev_tok, Some(&dev_id)).await;

    // Discovery capability check.
    let disc_key = "a".repeat(64);
    let disc_hash = hex::encode(Sha256::digest(disc_key.as_bytes()));
    ws.send(WsMsg::Text(
        json!({
            "type": "discovery",
            "endpoints": ["https://tunnel.example.com"],
            "grants": [disc_hash],
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;

    let unauth_disc = h
        .client
        .get(format!("{}/relay/discover/{dev_id}", h.url))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_disc.status(), StatusCode::UNAUTHORIZED);

    let ok_disc: Value = h
        .client
        .get(format!("{}/relay/discover/{dev_id}", h.url))
        .header("X-Discovery-Key", &disc_key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ok_disc["endpoints"], json!(["https://tunnel.example.com"]));

    // Binary streaming download with WINDOW chunks + ack.
    let total_chunks = WINDOW + 2;
    let payload_chunk = vec![b'z'; CHUNK];
    let total_len = CHUNK * total_chunks;
    let dl_url = format!(
        "{}/d/{dev_id}/api/sessions/{THREAD}/files/{}",
        h.url,
        "a".repeat(64)
    );
    let client = h.client.clone();
    let cookie_dl = cookie.clone();

    let reader_task = tokio::spawn(async move {
        let resp = client
            .get(&dl_url)
            .header("Cookie", cookie_dl)
            .header("Range", format!("bytes=0-{}", total_len - 1))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp.headers()
                .get("content-disposition")
                .unwrap()
                .to_str()
                .unwrap(),
            "attachment; filename=\"stream.bin\""
        );
        assert!(resp.headers().get("set-cookie").is_none());
        resp.bytes().await.unwrap()
    });

    let WsMsg::Text(req_txt) = ws.next().await.unwrap().unwrap() else {
        panic!("expected forwarded request");
    };
    let req_val: Value = serde_json::from_str(&req_txt).unwrap();
    let req_id = req_val["id"].as_str().unwrap().to_owned();
    assert_eq!(req_val["stream"], json!(true));
    assert_eq!(
        req_val["headers"]["Range"],
        json!(format!("bytes=0-{}", total_len - 1))
    );

    ws.send(WsMsg::Text(
        json!({
            "id": req_id,
            "type": "start",
            "status": 206,
            "length": total_len,
            "contentType": "application/octet-stream",
            "disposition": "attachment; filename=\"stream.bin\"",
            "headers": {
                "Accept-Ranges": "bytes",
                "Content-Range": format!("bytes 0-{}/{total_len}", total_len - 1),
                "ETag": "\"stream-v1\""
            }
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();

    let mut acks = 0usize;
    for _ in 0..total_chunks {
        let bin_frame = frame(&req_id, &payload_chunk).unwrap();
        ws.send(WsMsg::Binary(bin_frame.into())).await.unwrap();
        let WsMsg::Text(ack_txt) = ws.next().await.unwrap().unwrap() else {
            panic!("expected ack frame");
        };
        let ack_val: Value = serde_json::from_str(&ack_txt).unwrap();
        assert_eq!(ack_val, json!({ "type": "ack", "id": req_id }));
        acks += 1;
    }
    assert_eq!(acks, total_chunks);
    ws.send(WsMsg::Text(
        json!({ "id": req_id, "type": "end" }).to_string().into(),
    ))
    .await
    .unwrap();

    let downloaded = reader_task.await.unwrap();
    assert_eq!(downloaded.len(), total_len);
    assert!(downloaded.iter().all(|&b| b == b'z'));
    for _ in 0..40 {
        if h.relay.state.pending_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.relay.state.pending_count(), 0);
    assert_eq!(h.relay.state.buffered_bytes(), 0);

    // Static assets: workbench mode.js injection, ETag 304, gzip compression, and preview shell auth.
    let unauth_index = h
        .client
        .get(format!("{}/d/{dev_id}/", h.url))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_index.status(), StatusCode::FOUND);
    assert_eq!(
        unauth_index
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("/d/{dev_id}/relay/")
    );

    let authed_index = h
        .client
        .get(format!("{}/d/{dev_id}/", h.url))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(authed_index.status(), StatusCode::OK);
    let html = authed_index.text().await.unwrap();
    assert!(html.contains("<script src=\"/relay/mode.js\"></script>"));

    let raw_js_resp = h
        .client
        .get(format!("{}/app.js", h.url))
        .header("Accept-Encoding", "identity")
        .send()
        .await
        .unwrap();
    assert_eq!(raw_js_resp.status(), StatusCode::OK);
    let etag = raw_js_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let raw_js = raw_js_resp.bytes().await.unwrap();

    let gz_js_resp = h
        .client
        .get(format!("{}/app.js", h.url))
        .header("Accept-Encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(
        gz_js_resp
            .headers()
            .get("content-encoding")
            .unwrap()
            .to_str()
            .unwrap(),
        "gzip"
    );
    let gz_body = gz_js_resp.bytes().await.unwrap();
    let mut gunzipped = Vec::new();
    GzDecoder::new(&gz_body[..])
        .read_to_end(&mut gunzipped)
        .unwrap();
    assert_eq!(gunzipped, raw_js);

    let reval = h
        .client
        .get(format!("{}/app.js", h.url))
        .header("If-None-Match", &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(reval.status(), StatusCode::NOT_MODIFIED);
    assert!(reval.bytes().await.unwrap().is_empty());

    assert_eq!(
        h.client
            .get(format!("{}/html-preview-shell", h.url))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let preview_ok = h
        .client
        .get(format!("{}/d/{dev_id}/html-preview-shell", h.url))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(preview_ok.status(), StatusCode::OK);
    assert_eq!(
        preview_ok
            .headers()
            .get("x-frame-options")
            .unwrap()
            .to_str()
            .unwrap(),
        "SAMEORIGIN"
    );

    // Renewal when < 179 days left.
    let phone_secret = cookie
        .strip_prefix(&format!("{PHONE_COOKIE}="))
        .unwrap()
        .to_owned();
    let old_phone = h.relay.state.registry.phone(&phone_secret).unwrap();
    {
        let conn = rusqlite::Connection::open(h.relay.state.registry.db_path()).unwrap();
        let near_exp = bridge_relay::registry::now_seconds() + 60.0;
        conn.execute(
            "UPDATE phones SET expires=?1 WHERE id=?2",
            rusqlite::params![near_exp, old_phone.id],
        )
        .unwrap();
    }
    let renewed_resp = h
        .client
        .get(format!("{}/d/{dev_id}/api/auth", h.url))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert!(
        renewed_resp
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=15552000")
    );

    h.stop().await;
}

#[tokio::test]
async fn sse_updates_stream_inflight_revocation_content_encodings_and_shells() {
    let h = RelayHarness::start(Duration::from_secs(3)).await;
    let (dev_id, dev_tok, _) = h.register_device("EventHost").await;
    let mut ws = h.connect_ws(&dev_tok, true, None).await;
    let (cookie, csrf) = h.pair_phone(&dev_tok, Some(&dev_id)).await;

    // 1. All Content-Encoding combinations rejected with 415 without decompression.
    for encodings in [
        vec!["br"],
        vec!["gzip, identity"],
        vec!["identity", "gzip"],
        vec!["gzip", "identity"],
    ] {
        let mut req = h
            .client
            .post(format!("{}/relay/claim-status", h.url))
            .header("Origin", &h.url)
            .header("Content-Type", "application/json");
        for enc in encodings {
            req = req.header(reqwest::header::CONTENT_ENCODING, enc);
        }
        let resp = req.body("not compressed").send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    // Identity Content-Encoding preserves normal JSON and 4 KiB control limit.
    let status_ok = h
        .client
        .post(format!("{}/relay/device", h.url))
        .header("Authorization", format!("Bearer {dev_tok}"))
        .header("Content-Encoding", "identity")
        .json(&json!({ "action": "status" }))
        .send()
        .await
        .unwrap();
    assert_eq!(status_ok.status(), StatusCode::OK);

    let too_big_ctrl = h
        .client
        .post(format!("{}/relay/device", h.url))
        .header("Authorization", format!("Bearer {dev_tok}"))
        .header("Content-Encoding", "identity")
        .json(&json!({ "action": "status", "padding": "x".repeat(4096) }))
        .send()
        .await
        .unwrap();
    assert_eq!(too_big_ctrl.status(), StatusCode::BAD_REQUEST);

    // 2. Mermaid & Visualize shells enforce phone auth, no query string, and fixed CSP.
    for shell in ["/visualize-shell", "/mermaid-render-shell"] {
        assert_eq!(
            h.client
                .get(format!("{}/d/{dev_id}{shell}?extra=1", h.url))
                .header("Cookie", &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        let ok = h
            .client
            .get(format!("{}/d/{dev_id}{shell}", h.url))
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let csp = ok
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("sandbox allow-scripts"));
    }

    // Cross-site Sec-Fetch-Site allowed ONLY for inert public Mermaid renderer scripts.
    let cross_mermaid = h
        .client
        .get(format!("{}/mermaid-render-frame.js", h.url))
        .header("Sec-Fetch-Site", "cross-site")
        .header("Sec-Fetch-Dest", "script")
        .send()
        .await
        .unwrap();
    assert_eq!(cross_mermaid.status(), StatusCode::OK);

    let cross_app = h
        .client
        .get(format!("{}/app.js", h.url))
        .header("Sec-Fetch-Site", "cross-site")
        .header("Sec-Fetch-Dest", "script")
        .send()
        .await
        .unwrap();
    assert_eq!(cross_app.status(), StatusCode::UNAUTHORIZED);

    // 3. SSE /api/updates streaming with length=null and logout cancellation.
    let client = h.client.clone();
    let sse_url = format!("{}/d/{dev_id}/api/updates", h.url);
    let cookie_sse = cookie.clone();
    let csrf_sse = csrf.clone();
    let origin_sse = h.url.clone();

    let sse_task = tokio::spawn(async move {
        client
            .post(&sse_url)
            .header("Cookie", cookie_sse)
            .header("Origin", origin_sse)
            .header("X-CSRF-Token", csrf_sse)
            .json(&json!({ "specs": [{ "kind": "clients" }] }))
            .send()
            .await
            .unwrap()
    });

    let WsMsg::Text(sse_req_txt) = ws.next().await.unwrap().unwrap() else {
        panic!("expected sse forward");
    };
    let sse_req: Value = serde_json::from_str(&sse_req_txt).unwrap();
    let sse_id = sse_req["id"].as_str().unwrap().to_owned();
    assert_eq!(sse_req["stream"], json!(true));

    ws.send(WsMsg::Text(
        json!({
            "id": sse_id,
            "type": "start",
            "status": 200,
            "length": null,
            "contentType": "text/event-stream"
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();

    let mut sse_resp = sse_task.await.unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert_eq!(
        sse_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "text/event-stream"
    );
    assert!(sse_resp.headers().get("content-length").is_none());

    let event_bytes = b"data: {\"changed\":[0],\"unavailable\":[]}\n\n";
    ws.send(WsMsg::Binary(frame(&sse_id, event_bytes).unwrap().into()))
        .await
        .unwrap();
    let first_chunk = sse_resp.chunk().await.unwrap().unwrap();
    assert_eq!(&first_chunk[..], event_bytes);

    let WsMsg::Text(ack_txt) = ws.next().await.unwrap().unwrap() else {
        panic!("expected sse ack");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&ack_txt).unwrap(),
        json!({ "type": "ack", "id": sse_id })
    );

    // Revoking phone via /api/logout cancels in-flight SSE stream and clears pending.
    let logout_resp = h
        .client
        .post(format!("{}/d/{dev_id}/api/logout", h.url))
        .header("Cookie", &cookie)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &csrf)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);
    drop(sse_resp);

    for _ in 0..50 {
        if h.relay.state.pending_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.relay.state.pending_count(), 0);
    assert_eq!(h.relay.state.buffered_bytes(), 0);

    // Device WS connection from browser (with Origin header) must be rejected with 401.
    let ws_url = format!("ws://{}/relay/device/ws", h.relay.addr);
    let mut bad_ws_req = ws_url.into_client_request().unwrap();
    bad_ws_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {dev_tok}")).unwrap(),
    );
    bad_ws_req
        .headers_mut()
        .insert("Origin", HeaderValue::from_str(&h.url).unwrap());
    assert!(connect_async(bad_ws_req).await.is_err());

    h.stop().await;
}

#[tokio::test]
async fn full_device_controller_and_connector_lifecycle_in_pure_rust() {
    let h = RelayHarness::start(Duration::from_secs(3)).await;
    let reg = &h.relay.state.registry;

    // Registration, status, pause/disable, administrator revocation & re-registration
    let (dev_id, dev_tok, _) = h.register_device("RustConnectorHost").await;
    let status_offline: Value = h
        .device_action(&dev_tok, json!({ "action": "status" }))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(status_offline["online"], json!(false));

    let mut ws = h.connect_ws(&dev_tok, true, None).await;
    let status_online: Value = h
        .device_action(&dev_tok, json!({ "action": "status" }))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(status_online["online"], json!(true));

    let (cookie, _) = h.pair_phone(&dev_tok, Some(&dev_id)).await;

    // Device-side self-revocation closes socket and invalidates phone + device tokens
    let rev_resp = h
        .device_action(&dev_tok, json!({ "action": "revoke" }))
        .await;
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let _ = tokio::time::timeout(Duration::from_secs(2), ws.next()).await;

    let status_after_revoke = h
        .device_action(&dev_tok, json!({ "action": "status" }))
        .await;
    assert_eq!(status_after_revoke.status(), StatusCode::UNAUTHORIZED);

    let phone_after_revoke: Value = h
        .client
        .get(format!("{}/d/{dev_id}/api/auth", h.url))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(phone_after_revoke["authenticated"], json!(false));

    // Re-registration with a fresh invite succeeds cleanly
    let fresh_inv = reg.invite("RustConnectorHost", 24).unwrap().invitation;
    let rereg = h
        .client
        .post(format!("{}/relay/register", h.url))
        .json(&json!({ "invitation": fresh_inv, "name": "RustConnectorHostAgain" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rereg.status(), StatusCode::CREATED);

    h.stop().await;
}
