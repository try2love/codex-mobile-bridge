use super::http_fixtures::{
    BINDING_COOKIE_NAME, IOS_USER_AGENT, start_binding_recovery_server, start_cloud_server,
    start_download_server, start_event_server, start_reachability_server,
};
use super::runners::*;
use super::{repo_root, write_text};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn http_call(
    port: u16,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, String, Vec<u8>, usize) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let mut request = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    let header_bytes = request.len();
    stream.write_all(request.as_bytes()).expect("write request");
    if !body.is_empty() {
        stream.write_all(body).expect("write body");
    }
    stream.flush().expect("flush");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("read response");
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("HTTP header separator");
    let head = String::from_utf8_lossy(&response[..split]).into_owned();
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("HTTP status code");
    (status, head, response[split + 4..].to_vec(), header_bytes)
}

#[test]
fn generates_all_ios_swift_fixtures_from_production_sources() {
    let root = repo_root();
    let binding = generate_binding_recovery(&root).expect("binding recovery");
    assert!(binding.contains("enum DeviceBinding"));
    assert!(binding.contains("final class NoRedirect:"));
    assert!(binding.contains("iOS binding validation passed"));

    let channel = generate_channel_binding(&root).expect("channel binding");
    assert!(!channel.contains("PRODUCTION_MAIN_COMMIT"));
    assert!(!channel.contains("PRODUCTION_COOKIE_SELECTION"));
    assert!(!channel.contains("PRODUCTION_GATEWAY_IDENTITY"));
    assert!(!channel.contains("PRODUCTION_MOVE_CHANNEL_AND_PEER"));
    assert!(channel.contains("func moveChannel("));

    let cloud_home = generate_cloud_home(&root).expect("cloud home");
    for placeholder in [
        "GATE",
        "RECENT_MIGRATION",
        "MIGRATION",
        "RECENT",
        "ROUTING",
        "CLOUD",
        "DSH_NAVIGATION",
        "DOCUMENT_START",
        "CARD_ACTION",
    ] {
        assert!(
            !cloud_home.contains(&format!("\n{placeholder}\n")),
            "unreplaced {placeholder}"
        );
    }
    assert!(cloud_home.contains("struct CloudConnection"));

    let (cloud_network, policy) =
        generate_cloud_network(&root, None).expect("cloud network current");
    assert!(cloud_network.contains("var transferPath: CloudNetworkPath?"));
    assert!(cloud_network.contains("func receiveNetworkPath("));
    assert!(policy.contains("struct CloudNetworkPath:"));

    let cloud = generate_cloud(&root).expect("cloud");
    assert!(cloud.contains("func fetchCloud("));
    assert!(cloud.contains("func retireCloud()"));
    assert!(cloud.contains("func offlineGateway("));

    let downloads = generate_downloads(&root).expect("downloads");
    for placeholder in [
        "CLOUD_TYPE",
        "COOKIE_POLICY",
        "COOKIE_CLEANUP",
        "CREDENTIAL_ADAPTER",
    ] {
        assert!(!downloads.contains(placeholder), "unreplaced {placeholder}");
    }
    assert!(downloads.contains("manager.authorizationHeaders"));

    let events_full = generate_events(&root, false).expect("events full");
    let events_cloud = generate_events(&root, true).expect("events cloud-only");
    assert!(events_full.contains("controller.origin = first"));
    assert!(!events_cloud.contains("controller.origin = first"));
    assert!(events_cloud.contains("// Cloud-only foreground reception"));

    let mermaid = generate_mermaid_navigation(&root).expect("mermaid navigation");
    assert!(mermaid.contains("isIsolatedShell"));

    let native_nav = generate_native_navigation(&root).expect("native navigation");
    assert!(!native_nav.contains("TOKEN"));
    assert!(!native_nav.contains("GUARD"));
    assert!(native_nav.contains("var nativeMainNavigation:"));

    let routing = generate_notification_routing(&root).expect("notification routing");
    assert!(routing.contains("didReceive response:"));
    assert!(routing.contains("iOS notification routing passed"));

    let temp = tempfile::tempdir().expect("tempdir");
    let (source_swift, main_swift, binary) =
        prepare_notification_source_bundle(&root, temp.path()).expect("source bundle");
    assert!(source_swift.is_file());
    assert!(main_swift.is_file());
    assert_eq!(
        binary,
        temp.path()
            .join("SourceTests.app/Contents/MacOS/source-tests")
    );
    for provider in ["codex", "claude", "deepseek", "zcode", "antigravity"] {
        assert!(
            temp.path()
                .join(format!("SourceTests.app/Contents/Resources/{provider}.png"))
                .is_file()
        );
    }

    let sources = generate_notification_sources(&root).expect("notification sources");
    assert!(!sources.contains("METHODS"));
    assert!(sources.contains("func setNotificationSource("));

    let reachability = generate_reachability(&root).expect("reachability");
    assert!(reachability.starts_with("import Foundation\nfinal class GatewayReachability:"));
}

#[test]
fn cli_parsers_preserve_script_flags_and_reject_unknown_options() {
    let parsed = parse_channel_binding_args(&[
        "--compile-only".into(),
        "--device".into(),
        "SIM-UDID".into(),
        "--focus=ownership".into(),
    ])
    .expect("valid channel-binding args");
    assert_eq!(
        parsed,
        ChannelBindingArgs {
            device: "SIM-UDID".into(),
            compile_only: true,
            focus: "ownership".into(),
        }
    );
    assert!(parse_channel_binding_args(&["--focus=invalid".into()]).is_err());

    let cloud_net = parse_cloud_network_args(&[
        "--generate-only".into(),
        "--baseline-ref".into(),
        "HEAD".into(),
    ])
    .expect("valid cloud-network args");
    assert_eq!(
        cloud_net,
        CloudNetworkArgs {
            baseline_ref: Some("HEAD".into()),
            generate_only: true,
        }
    );

    let temp = tempfile::tempdir().expect("tempdir");
    // Exercise --generate-only end to end without mutating the shared .tmp workdir.
    let (fixture_text, _) = generate_cloud_network(&repo_root(), None).expect("generate");
    let out = temp.path().join("CloudNetworkFixture.swift");
    write_text(&out, &fixture_text).expect("write");
    assert!(out.is_file());
}

#[test]
fn binding_recovery_server_matches_auth_cookie_redirect_and_oversize_contract() {
    let (mut server, state) = start_binding_recovery_server().expect("start server");
    let port = server.port();
    let scoped_cookie = format!("{BINDING_COOKIE_NAME}=valid-device-binding");
    let (_, _, body, _) = http_call(
        port,
        "GET",
        "/api/auth",
        &[("User-Agent", IOS_USER_AGENT), ("Cookie", &scoped_cookie)],
        &[],
    );
    let parsed: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(
        parsed,
        json!({ "authenticated": true, "cookieName": BINDING_COOKIE_NAME })
    );

    http_call(port, "GET", "/control/redirect", &[], &[]);
    let (status, head, _, _) = http_call(
        port,
        "GET",
        "/api/auth",
        &[("User-Agent", IOS_USER_AGENT)],
        &[],
    );
    assert_eq!(status, 302);
    assert!(head.contains("Location: /capture"));

    http_call(port, "GET", "/control/oversize", &[], &[]);
    let (_, _, big, _) = http_call(
        port,
        "GET",
        "/api/auth",
        &[("User-Agent", IOS_USER_AGENT)],
        &[],
    );
    assert!(big.len() > 65_537);

    http_call(port, "GET", "/control/legacy", &[], &[]);
    let (_, _, legacy, _) = http_call(
        port,
        "GET",
        "/api/auth",
        &[
            ("User-Agent", IOS_USER_AGENT),
            ("Cookie", "codex_mobile_session=valid-device-binding"),
        ],
        &[],
    );
    let legacy_json: Value = serde_json::from_slice(&legacy).expect("legacy json");
    assert_eq!(
        legacy_json,
        json!({ "authenticated": true, "relay": false, "trustedDevice": true })
    );

    state.check().expect("no protocol failures");
    server.shutdown();
}

#[test]
fn cloud_download_event_and_reachability_loopback_servers_enforce_verification_contracts() {
    let (mut cloud_server, cloud_state) = start_cloud_server().expect("cloud server");
    let cloud_port = cloud_server.port();
    let cloud_origin = cloud_server.base_url();
    let grant = "a".repeat(32);
    for range in ["bytes=0-15", "bytes=16-31", "bytes=32-47"] {
        let (status, _, body, _) = http_call(
            cloud_port,
            "GET",
            "/api/sessions/1",
            &[
                ("X-CMB-Cloud-View", &grant),
                ("Origin", &cloud_origin),
                ("Range", range),
            ],
            &[],
        );
        assert_eq!(status, 206);
        assert_eq!(body.len(), 16);
    }
    assert!(cloud_state.verify(&cloud_origin).is_err());
    for path in [
        "/api/mobile/events?after=42&appUpdates=1",
        "/api/mobile/events?after=43",
    ] {
        let headers = [
            ("X-CMB-Cloud-View", grant.as_str()),
            ("Origin", cloud_origin.as_str()),
        ];
        assert_eq!(http_call(cloud_port, "GET", path, &headers, &[]).0, 200);
    }
    cloud_state
        .verify(&cloud_origin)
        .expect("cloud verification passes");
    cloud_server.shutdown();

    let (mut dl_server, dl_state) = start_download_server().expect("download server");
    let dl_port = dl_server.port();
    let dl_origin = dl_server.base_url();
    for (target, cookie_init, cookie_renewed) in [
        (
            "/api/download",
            "codex_mobile_session=fixture",
            "codex_mobile_session=renewed",
        ),
        (
            "/d/01234567-89ab-cdef-0123-456789abcdef/api/desktop-sessions/claude/workspace/download",
            "bridge_dev_web_client=fixture",
            "bridge_dev_web_client=renewed",
        ),
    ] {
        let (s1, _, _, _) = http_call(
            dl_port,
            "GET",
            &format!("{target}?case=pause"),
            &[
                ("Range", "bytes=0-31"),
                ("Cookie", cookie_init),
                ("Origin", &dl_origin),
                ("User-Agent", IOS_USER_AGENT),
            ],
            &[],
        );
        assert_eq!(s1, 206);
        let (s2, _, _, _) = http_call(
            dl_port,
            "GET",
            &format!("{target}?case=pause"),
            &[
                ("Range", "bytes=32-63"),
                ("If-Range", "\"fixture\""),
                ("Cookie", cookie_renewed),
                ("Origin", &dl_origin),
                ("User-Agent", IOS_USER_AGENT),
            ],
            &[],
        );
        assert_eq!(s2, 206);
        let (s3, _, _, _) = http_call(
            dl_port,
            "GET",
            &format!("{target}?case=revoked"),
            &[
                ("Range", "bytes=0-15"),
                ("Cookie", cookie_init),
                ("Origin", &dl_origin),
                ("User-Agent", IOS_USER_AGENT),
            ],
            &[],
        );
        assert_eq!(s3, 206);
    }
    dl_state.verify().expect("download verification passes");
    dl_server.shutdown();

    let (mut ev_server, ev_state) = start_event_server().expect("event server");
    let ev_port = ev_server.port();
    let ev_origin = ev_server.base_url();
    http_call(ev_port, "GET", "/control?cursor=201&appUpdate=1", &[], &[]);
    let (status, _, body, sent_bytes) = http_call(
        ev_port,
        "GET",
        "/api/mobile/events?after=200&appUpdates=1",
        &[("User-Agent", IOS_USER_AGENT), ("Origin", &ev_origin)],
        &[],
    );
    assert_eq!(status, 200);
    let ev_json: Value = serde_json::from_slice(&body).expect("events json");
    assert_eq!(ev_json["cursor"], 201);
    assert_eq!(ev_json["events"][0]["kind"], "attention");
    assert!(ev_json.get("appUpdate").is_some());
    let recorded = ev_state.requests_snapshot();
    assert_eq!(recorded[0]["requestBytes"], sent_bytes);
    assert_eq!(recorded[0]["responseBodyBytes"], body.len());
    let read_body = br#"{"streamId":"fixture-stream","through":201}"#;
    let (post_status, _, post_resp, _) = http_call(
        ev_port,
        "POST",
        "/api/mobile/events/read",
        &[("User-Agent", IOS_USER_AGENT), ("Origin", &ev_origin)],
        read_body,
    );
    assert_eq!(post_status, 200);
    let post_json: Value = serde_json::from_slice(&post_resp).expect("read json");
    assert_eq!(post_json["clients"][0]["unread"], 0);
    ev_state
        .verify(&ev_origin)
        .expect("event metadata verified");
    ev_server.shutdown();

    let (mut reach_server, reach_state) = start_reachability_server().expect("reachability");
    let reach_port = reach_server.port();
    assert_eq!(
        http_call(reach_port, "GET", "/error/api/auth", &[], &[]).0,
        503
    );
    assert_eq!(
        http_call(reach_port, "GET", "/redirect/api/auth", &[], &[]).0,
        302
    );
    assert!(reach_state.verify().is_err());
    reach_server.shutdown();
}

#[test]
fn inbox_handoff_and_push_registration_keep_their_source_and_device() {
    let (mut server, state) = start_event_server().unwrap();
    let port = server.port();
    let origin = server.base_url();
    let headers = [
        ("Origin", origin.as_str()),
        ("User-Agent", IOS_USER_AGENT),
        ("X-Bridge-Inbox-Receipt", "request"),
        ("X-Bridge-Inbox-Followup", "1"),
    ];
    http_call(
        port,
        "GET",
        "/control?cursor=506&stream=handoff&longPoll=2&age=8000&seen=1",
        &[],
        &[],
    );
    let (_, _, body, _) = http_call(port, "GET", "/api/mobile/events?after=501", &headers, &[]);
    let inbox: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(inbox["inboxReceipt"], "a".repeat(64));
    assert_eq!(inbox["inboxFollowupReceipt"], "b".repeat(64));
    assert_eq!(inbox["longPoll"], 60);
    assert_eq!(inbox["revision"], format!("{:032x}", 1));
    assert_eq!(inbox["events"][0]["sessionTitle"], "Chat a");
    assert_eq!(inbox["events"][2]["kind"], "attention");
    assert!(inbox["events"][2].get("sessionTitle").is_none());
    assert_eq!(inbox["events"][4]["unread"], false);
    assert_eq!(inbox["events"][4]["ageMs"], 8000);
    let next = format!("/api/mobile/events?after=506&wait=60&revision={:032x}", 1);
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| http_call(port, "GET", &next, &headers, &[]));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while state.requests_snapshot().len() < 2 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        http_call(port, "GET", "/control?cursor=507", &[], &[]);
        let body = pending.join().unwrap().2;
        let updated: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(updated["cursor"], 507);
        assert_ne!(updated["revision"], inbox["revision"]);
    });
    state.verify(&origin).unwrap();
    let auth = [
        ("Origin", origin.as_str()),
        ("Cookie", "codex_mobile_session=fixture"),
        ("X-CSRF-Token", "fixture"),
    ];
    let register = json!({"kind":"apns", "deviceId":"one", "token":"ab".repeat(32)}).to_string();
    let post = |headers: &[(&str, &str)], body: &str| {
        http_call(port, "POST", "/api/mobile/push", headers, body.as_bytes()).0
    };
    assert_eq!(post(&auth[..2], &register), 403);
    assert_eq!(post(&auth, &register), 200);
    assert_eq!(post(&auth, &register), 403);
    assert_eq!(
        post(&auth, r#"{"kind":"apns","enabled":false,"deviceId":"two"}"#),
        403
    );
    assert_eq!(
        post(&auth, r#"{"kind":"apns","enabled":false,"deviceId":"one"}"#),
        200
    );
    server.shutdown();
}
