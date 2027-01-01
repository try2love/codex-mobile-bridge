use bridge_relay::admin::ADMIN_COOKIE;
use bridge_relay::server::{PHONE_COOKIE, RunningRelay};
use futures_util::StreamExt;
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Value, json};
use std::process::Command;
use std::time::Duration;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

struct AdminHarness {
    temp: tempfile::TempDir,
    relay: RunningRelay,
    client: Client,
    url: String,
}

impl AdminHarness {
    async fn start() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let relay = RunningRelay::start(
            temp.path(),
            "http://127.0.0.1:1",
            "127.0.0.1",
            0,
            true,
            Duration::from_secs(5),
        )
        .await
        .expect("start relay");
        let url = relay.url();
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .build()
            .expect("reqwest client");
        Self {
            temp,
            relay,
            client,
            url,
        }
    }

    async fn login(&self, key: Option<String>) -> (String, String) {
        let key = key.unwrap_or_else(|| {
            self.relay
                .state
                .registry
                .rotate_admin_token()
                .expect("rotate admin token")
        });
        let response = self
            .client
            .post(format!("{}/relay/admin/login", self.url))
            .header("Origin", &self.url)
            .json(&json!({ "key": key }))
            .send()
            .await
            .expect("login request");
        assert_eq!(response.status(), StatusCode::OK);
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .expect("Set-Cookie header")
            .to_str()
            .expect("utf-8 cookie")
            .to_owned();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains("Path=/relay/admin/"));
        assert!(!set_cookie.contains(&key));
        let cookie_pair = set_cookie
            .split(';')
            .next()
            .expect("cookie pair")
            .to_owned();
        let secret = cookie_pair
            .strip_prefix(&format!("{ADMIN_COOKIE}="))
            .expect("admin cookie prefix")
            .to_owned();
        let body: Value = response.json().await.expect("login json");
        let csrf = body["csrf"].as_str().expect("csrf").to_owned();
        (secret, csrf)
    }

    async fn stop(self) {
        self.relay.stop().await;
    }
}

#[tokio::test]
async fn disabled_by_default_and_no_public_data_or_initialization() {
    let h = AdminHarness::start().await;
    h.relay
        .state
        .registry
        .invite("private-owner", 24)
        .expect("invite");

    let resp = h
        .client
        .get(format!("{}/relay/admin/session", h.url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let session_json: Value = resp.json().await.unwrap();
    assert_eq!(
        session_json,
        json!({ "authenticated": false, "configured": false })
    );

    for (path, body) in [
        ("overview", None),
        ("invite", Some(json!({ "owner": "bad" }))),
        ("revoke", Some(json!({ "deviceId": "bad" }))),
        ("logout", Some(json!({}))),
    ] {
        let req = match body {
            None => h.client.get(format!("{}/relay/admin/{path}", h.url)),
            Some(payload) => h
                .client
                .post(format!("{}/relay/admin/{path}", h.url))
                .json(&payload),
        };
        let r = req.send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let text = r.text().await.unwrap();
        assert!(!text.contains("private-owner"));
    }

    let login = h
        .client
        .post(format!("{}/relay/admin/login", h.url))
        .header("Origin", &h.url)
        .json(&json!({ "key": "anything" }))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::UNAUTHORIZED);

    let admin_html = h
        .client
        .get(format!("{}/relay/admin/", h.url))
        .send()
        .await
        .unwrap();
    assert_eq!(admin_html.status(), StatusCode::OK);
    assert_eq!(
        admin_html
            .headers()
            .get("cache-control")
            .unwrap()
            .to_str()
            .unwrap(),
        "no-store"
    );
    assert!(
        admin_html
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );

    h.stop().await;
}

#[tokio::test]
async fn terminal_invitation_web_invitation_device_online_and_revoke() {
    let h = AdminHarness::start().await;
    let (cookie_secret, csrf) = h.login(None).await;
    let cookie_hdr = format!("{ADMIN_COOKIE}={cookie_secret}");

    let bin = env!("CARGO_BIN_EXE_bridge-relay");
    let cli_out = Command::new(bin)
        .args([
            "--data-dir",
            h.temp.path().to_str().unwrap(),
            "invite",
            "--owner",
            "CLI Alice",
        ])
        .output()
        .expect("run bridge-relay cli");
    assert!(cli_out.status.success());
    let cli_json: Value = serde_json::from_slice(&cli_out.stdout).unwrap();
    let cli_invite = cli_json["invitation"].as_str().unwrap().to_owned();

    let invite_resp = h
        .client
        .post(format!("{}/relay/admin/invite", h.url))
        .header("Cookie", &cookie_hdr)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &csrf)
        .json(&json!({ "owner": "Web Bob", "hours": 1 }))
        .send()
        .await
        .unwrap();
    assert_eq!(invite_resp.status(), StatusCode::CREATED);
    let invite_body: Value = invite_resp.json().await.unwrap();
    let invitation = invite_body["invitation"].as_str().unwrap().to_owned();

    let reg = &h.relay.state.registry;
    let device = reg.register(&invitation, "Bob computer").unwrap();
    let phone_pair = reg.pair(&device.device_id).unwrap();
    let claim = reg.claim(&phone_pair.token, "Bob phone").unwrap();
    reg.approve(&device.device_id, &phone_pair.id, true)
        .unwrap();
    let (_, phone_token_opt) = reg.consume(&claim, None).unwrap();
    let phone_token = phone_token_opt.unwrap();

    let ws_url = format!("ws://{}/relay/device/ws", h.relay.addr);
    let mut ws_req = ws_url.into_client_request().unwrap();
    ws_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", device.device_token)).unwrap(),
    );
    let (mut ws, _) = connect_async(ws_req).await.expect("ws connect");

    let overview = h
        .client
        .get(format!("{}/relay/admin/overview", h.url))
        .header("Cookie", &cookie_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(overview.status(), StatusCode::OK);
    let body: Value = overview.json().await.unwrap();
    assert_eq!(body["devices"][0]["online"], json!(true));
    let owners: std::collections::HashSet<&str> = body["invitations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["owner"].as_str().unwrap())
        .collect();
    assert!(owners.contains("CLI Alice") && owners.contains("Web Bob"));

    let serialized = serde_json::to_string(&body).unwrap();
    for secret in [
        invitation.as_str(),
        cli_invite.as_str(),
        device.device_token.as_str(),
        phone_token.as_str(),
    ] {
        assert!(!serialized.contains(secret));
    }
    let web_bob = body["invitations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["owner"] == "Web Bob")
        .unwrap();
    assert_eq!(web_bob["used"], json!(1));
    assert!(reg.register(&invitation, "replay").is_err());

    let revoke_resp = h
        .client
        .post(format!("{}/relay/admin/revoke", h.url))
        .header("Cookie", &cookie_hdr)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &csrf)
        .json(&json!({ "deviceId": device.device_id }))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_resp.status(), StatusCode::OK);

    let closed_frame = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("ws close within 2s");
    assert!(
        closed_frame.is_none()
            || matches!(
                closed_frame,
                Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_))
            )
    );

    assert!(reg.phone(&phone_token).is_err());
    assert!(reg.device(&device.device_token).is_err());

    let after: Value = h
        .client
        .get(format!("{}/relay/admin/overview", h.url))
        .header("Cookie", &cookie_hdr)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after["devices"][0]["online"], json!(false));
    assert_eq!(after["devices"][0]["revoked"], json!(1));

    h.stop().await;
}

#[tokio::test]
async fn phone_device_and_admin_credentials_are_not_interchangeable() {
    let h = AdminHarness::start().await;
    let (admin_secret, admin_csrf) = h.login(None).await;
    let admin_cookie = format!("{ADMIN_COOKIE}={admin_secret}");

    let reg = &h.relay.state.registry;
    let inv = reg.invite("Alice", 24).unwrap();
    let device = reg.register(&inv.invitation, "Alice computer").unwrap();
    let pair = reg.pair(&device.device_id).unwrap();
    let claim = reg.claim(&pair.token, "Phone").unwrap();
    reg.approve(&device.device_id, &pair.id, true).unwrap();
    let (_, phone_opt) = reg.consume(&claim, None).unwrap();
    let phone = phone_opt.unwrap();

    for (hdr_name, hdr_val) in [
        ("Authorization", format!("Bearer {}", device.device_token)),
        ("Cookie", format!("{PHONE_COOKIE}={phone}")),
        ("Cookie", format!("{ADMIN_COOKIE}={phone}")),
    ] {
        let resp = h
            .client
            .get(format!("{}/relay/admin/overview", h.url))
            .header(hdr_name, hdr_val)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let api_resp = h
        .client
        .get(format!("{}/api/sessions", h.url))
        .header("Cookie", &admin_cookie)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &admin_csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(api_resp.status(), StatusCode::UNAUTHORIZED);

    let dev_resp = h
        .client
        .post(format!("{}/relay/device", h.url))
        .header("Cookie", &admin_cookie)
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &admin_csrf)
        .json(&json!({ "action": "status" }))
        .send()
        .await
        .unwrap();
    assert_eq!(dev_resp.status(), StatusCode::UNAUTHORIZED);

    h.stop().await;
}

#[tokio::test]
async fn admin_writes_require_origin_csrf_and_correct_host() {
    let h = AdminHarness::start().await;
    let (admin_secret, admin_csrf) = h.login(None).await;
    let admin_cookie = format!("{ADMIN_COOKIE}={admin_secret}");

    #[derive(Clone, Copy)]
    enum Mutation {
        NoOrigin,
        BadOrigin,
        NoCsrf,
        BadCsrf,
        BadHost,
        CrossSite,
    }

    for mutation in [
        Mutation::NoOrigin,
        Mutation::BadOrigin,
        Mutation::NoCsrf,
        Mutation::BadCsrf,
        Mutation::BadHost,
        Mutation::CrossSite,
    ] {
        for (path, body) in [
            ("invite", json!({ "owner": "bad" })),
            ("revoke", json!({ "deviceId": "bad" })),
            ("logout", json!({})),
        ] {
            let mut req = h
                .client
                .post(format!("{}/relay/admin/{path}", h.url))
                .header("Cookie", &admin_cookie);
            match mutation {
                Mutation::NoOrigin => {
                    req = req.header("X-CSRF-Token", &admin_csrf);
                }
                Mutation::BadOrigin => {
                    req = req
                        .header("Origin", "https://evil.example")
                        .header("X-CSRF-Token", &admin_csrf);
                }
                Mutation::NoCsrf => {
                    req = req.header("Origin", &h.url);
                }
                Mutation::BadCsrf => {
                    req = req.header("Origin", &h.url).header("X-CSRF-Token", "wrong");
                }
                Mutation::BadHost => {
                    req = req
                        .header("Origin", &h.url)
                        .header("X-CSRF-Token", &admin_csrf)
                        .header("Host", "evil.example");
                }
                Mutation::CrossSite => {
                    req = req
                        .header("Origin", &h.url)
                        .header("X-CSRF-Token", &admin_csrf)
                        .header("Sec-Fetch-Site", "cross-site");
                }
            }
            let resp = req.json(&body).send().await.unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }
    }
    assert!(h.relay.state.registry.invitations().unwrap().is_empty());

    let no_origin_login = h
        .client
        .post(format!("{}/relay/admin/login", h.url))
        .json(&json!({ "key": "bad" }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin_login.status(), StatusCode::UNAUTHORIZED);

    h.relay.state.set_secure_for_test(true);
    let key = h.relay.state.registry.rotate_admin_token().unwrap();
    let secure_login = h
        .client
        .post(format!("{}/relay/admin/login", h.url))
        .header("Origin", &h.url)
        .json(&json!({ "key": key }))
        .send()
        .await
        .unwrap();
    assert_eq!(secure_login.status(), StatusCode::OK);
    assert!(
        secure_login
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Secure")
    );

    h.stop().await;
}

#[tokio::test]
async fn cli_rotation_session_expiry_and_logout() {
    let h = AdminHarness::start().await;
    let key = h.relay.state.registry.rotate_admin_token().unwrap();
    let (old_cookie, _) = h.login(Some(key.clone())).await;

    let bin = env!("CARGO_BIN_EXE_bridge-relay");
    let cli_out = Command::new(bin)
        .args(["--data-dir", h.temp.path().to_str().unwrap(), "admin-token"])
        .output()
        .expect("run bridge-relay admin-token");
    assert!(cli_out.status.success());
    let new_key = serde_json::from_slice::<Value>(&cli_out.stdout).unwrap()["adminToken"]
        .as_str()
        .unwrap()
        .to_owned();

    let old_overview = h
        .client
        .get(format!("{}/relay/admin/overview", h.url))
        .header("Cookie", format!("{ADMIN_COOKIE}={old_cookie}"))
        .send()
        .await
        .unwrap();
    assert_eq!(old_overview.status(), StatusCode::UNAUTHORIZED);

    let old_login = h
        .client
        .post(format!("{}/relay/admin/login", h.url))
        .header("Origin", &h.url)
        .json(&json!({ "key": key }))
        .send()
        .await
        .unwrap();
    assert_eq!(old_login.status(), StatusCode::UNAUTHORIZED);

    let (cookie_secret, csrf) = h.login(Some(new_key.clone())).await;
    let sqlite_bytes = std::fs::read(h.relay.state.registry.db_path()).unwrap();
    let sqlite_lossy = String::from_utf8_lossy(&sqlite_bytes);
    assert!(!sqlite_lossy.contains(&new_key));
    assert!(!sqlite_lossy.contains(&cookie_secret));

    let logout_resp = h
        .client
        .post(format!("{}/relay/admin/logout", h.url))
        .header("Cookie", format!("{ADMIN_COOKIE}={cookie_secret}"))
        .header("Origin", &h.url)
        .header("X-CSRF-Token", &csrf)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);
    assert!(
        logout_resp
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );

    let after_logout = h
        .client
        .get(format!("{}/relay/admin/overview", h.url))
        .header("Cookie", format!("{ADMIN_COOKIE}={cookie_secret}"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

    let (cookie_secret2, _) = h.login(Some(new_key)).await;
    {
        let conn = rusqlite::Connection::open(h.relay.state.registry.db_path()).unwrap();
        conn.execute("UPDATE admin_sessions SET expires=0", [])
            .unwrap();
    }
    let expired_resp = h
        .client
        .get(format!("{}/relay/admin/overview", h.url))
        .header("Cookie", format!("{ADMIN_COOKIE}={cookie_secret2}"))
        .send()
        .await
        .unwrap();
    assert_eq!(expired_resp.status(), StatusCode::UNAUTHORIZED);

    h.stop().await;
}

#[tokio::test]
async fn login_rate_limit_and_invitation_validation() {
    let h = AdminHarness::start().await;
    let (cookie_secret, csrf) = h.login(None).await;
    let cookie_hdr = format!("{ADMIN_COOKIE}={cookie_secret}");

    for hours in [json!(true), json!(0), json!(721), json!(1.5), json!("24")] {
        let resp = h
            .client
            .post(format!("{}/relay/admin/invite", h.url))
            .header("Cookie", &cookie_hdr)
            .header("Origin", &h.url)
            .header("X-CSRF-Token", &csrf)
            .json(&json!({ "owner": "Alice", "hours": hours }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }
    assert!(h.relay.state.registry.invitations().unwrap().is_empty());

    // 1 attempt consumed by h.login(), plus 29 wrong attempts = 30 attempts in window.
    for _ in 0..29 {
        let resp = h
            .client
            .post(format!("{}/relay/admin/login", h.url))
            .header("Origin", &h.url)
            .json(&json!({ "key": "wrong" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
    let limited = h
        .client
        .post(format!("{}/relay/admin/login", h.url))
        .header("Origin", &h.url)
        .json(&json!({ "key": "wrong" }))
        .send()
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);

    h.stop().await;
}
