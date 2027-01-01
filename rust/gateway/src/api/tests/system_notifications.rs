use super::*;
use crate::notifications::{self, system};
use bridge_providers::notifications::{read_json, save_settings, write_json};
use std::sync::atomic::{AtomicU16, Ordering};
use tokio::sync::mpsc;

struct Server(tokio::task::JoinHandle<()>);
impl Drop for Server {
    fn drop(&mut self) {
        self.0.abort();
    }
}
async fn serve(fixture: &mut ApiFixture, correct_instance: bool) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let service = Arc::get_mut(&mut fixture.service).unwrap();
    service.origin = format!("http://{}", listener.local_addr().unwrap());
    service.system_notifications = Arc::new(system::Sources::new(vec![
        listener.local_addr().unwrap(),
        // A synthetic LAN source for deterministic routing tests; native
        // lifecycle coverage separately uses sockets bound by RunningGateway.
        "192.168.10.3:4949".parse().unwrap(),
    ]));
    let app = if correct_instance {
        router(fixture.service.clone())
    } else {
        axum::Router::new().route(
            "/api/health",
            get(|| async {
                Json(json!({"service":"codex-mobile-bridge","instanceId":Uuid::new_v4()}))
            }),
        )
    };
    Server(tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    }))
}
type Captured = (HeaderMap, String);
async fn receiver() -> (
    String,
    Arc<AtomicU16>,
    mpsc::UnboundedReceiver<Captured>,
    Server,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::unbounded_channel();
    let status = Arc::new(AtomicU16::new(200));
    let code = status.clone();
    let handler = post(move |headers: HeaderMap, body: axum::body::Bytes| {
        let tx = tx.clone();
        let code = code.clone();
        async move {
            tx.send((headers, String::from_utf8(body.to_vec()).unwrap()))
                .unwrap();
            StatusCode::from_u16(code.load(Ordering::Acquire)).unwrap()
        }
    });
    let app = axum::Router::new()
        .route("/", handler.clone())
        .route("/fixture", handler);
    let server = Server(tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    }));
    (url, status, rx, server)
}
fn configure(fixture: &ApiFixture, url: &str) {
    save_settings(
        &fixture.service.profile_root,
        &json!({"enabled":true,"server":url,"topic":"fixture",
            "token":"private-notification-token","mobileEnabled":false,
            "addressName":"隔离网关","addressEnabled":true,"securityEnabled":true}),
    )
    .unwrap();
}
fn ledger(fixture: &ApiFixture) -> Value {
    read_json(
        &fixture
            .service
            .profile_root
            .join("notification-delivery.json"),
        json!({}),
    )
    .unwrap()
}
fn rewrite(fixture: &ApiFixture, mut update: impl FnMut(&mut Value)) {
    let mut value = ledger(fixture);
    for record in value.as_object_mut().unwrap().values_mut() {
        update(record);
    }
    write_json(
        &fixture
            .service
            .profile_root
            .join("notification-delivery.json"),
        &value,
    )
    .unwrap();
}
fn durable(fixture: &mut ApiFixture) {
    let service = Arc::get_mut(&mut fixture.service).unwrap();
    service.auth = Arc::new(
        Auth::open(
            &service.profile,
            bridge_storage::AuthStateStore::open(&service.directory).unwrap(),
        )
        .unwrap(),
    );
}
async fn block(fixture: &ApiFixture) -> Uuid {
    for _ in 0..5 {
        assert!(
            !fixture
                .service
                .auth
                .password(
                    fixture.service.profile.clone(),
                    "admin".into(),
                    "wrong-password".into(),
                    "192.0.2.10".parse().unwrap(),
                )
                .await
                .unwrap()
        );
    }
    fixture.service.auth.notification_blocks().unwrap()[0].id
}

#[tokio::test]
async fn system_addresses_require_the_live_instance_and_keep_secret_free_receipts() {
    let mut fixture = api_fixture(None);
    let (url, _, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    let _gateway = serve(&mut fixture, true).await;
    system::poll(&fixture.service).await;
    system::poll(&fixture.service).await;
    let records = ledger(&fixture);
    assert_eq!(records.as_object().unwrap().len(), 1);
    assert!(!records.to_string().contains("192.168"));
    assert!(!records.to_string().contains("private-notification-token"));
    assert!(!records.to_string().contains(&url));
    notifications::deliver_one(&fixture.service).await;
    let (headers, body) = received.try_recv().unwrap();
    assert_eq!(
        headers["authorization"],
        "Bearer private-notification-token"
    );
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["click"], "https://192.168.10.3:4949");
    assert!(body.contains("隔离网关已启动"));
    assert!(body.contains("https://192.168.10.3:4949"));
    assert!(!body.contains("127.0.0.1"));
    system::poll(&fixture.service).await;
    assert!(!notifications::deliver_one(&fixture.service).await);
    assert!(received.try_recv().is_err());
    assert!(
        ledger(&fixture)
            .as_object()
            .unwrap()
            .values()
            .all(|r| r["delivered"] == true)
    );
}

#[tokio::test]
async fn system_addresses_reject_wrong_health_unready_sources_and_shutdown() {
    let mut fixture = api_fixture(None);
    let (url, _, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    // The saved configuration alone cannot announce an entry.
    system::poll(&fixture.service).await;
    assert_eq!(ledger(&fixture), json!({}));
    let _gateway = serve(&mut fixture, false).await;
    system::poll(&fixture.service).await;
    assert_eq!(ledger(&fixture), json!({}));
    fixture.service.shutdown.cancel();
    system::poll(&fixture.service).await;
    assert_eq!(ledger(&fixture), json!({}));
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn system_addresses_retry_only_current_targets_and_cancel_stale_instances() {
    let mut fixture = api_fixture(None);
    let (url, status, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    let _gateway = serve(&mut fixture, true).await;
    status.store(503, Ordering::Release);
    system::poll(&fixture.service).await;
    assert!(notifications::deliver_one(&fixture.service).await);
    assert!(received.try_recv().is_ok());
    let value = ledger(&fixture);
    let record = value.as_object().unwrap().values().next().unwrap();
    assert_eq!(record["attempts"], 1);
    assert!(record["next"].as_f64().unwrap() >= record["time"].as_f64().unwrap() + 10.0);
    assert!(record.get("sendingUntil").is_none());
    rewrite(&fixture, |r| r["next"] = json!(0));
    save_settings(
        &fixture.service.profile_root,
        &json!({"topic":"replacement"}),
    )
    .unwrap();
    notifications::deliver_one(&fixture.service).await;
    assert!(
        ledger(&fixture)
            .as_object()
            .unwrap()
            .values()
            .all(|r| r["cancelled"] == true)
    );
    assert!(received.try_recv().is_err());
    system::poll(&fixture.service).await;
    rewrite(&fixture, |r| {
        if r["cancelled"] != true {
            r["event"] = json!(Uuid::new_v4());
        }
    });
    notifications::deliver_one(&fixture.service).await;
    assert!(
        ledger(&fixture)
            .as_object()
            .unwrap()
            .values()
            .all(|r| r["cancelled"] == true)
    );
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn system_addresses_cancel_when_disabled_or_shutdown_before_dispatch() {
    for shutdown in [false, true] {
        let mut fixture = api_fixture(None);
        let (url, _, mut received, _receiver) = receiver().await;
        configure(&fixture, &url);
        let _gateway = serve(&mut fixture, true).await;
        system::poll(&fixture.service).await;
        assert_eq!(ledger(&fixture).as_object().unwrap().len(), 1);
        if shutdown {
            fixture.service.shutdown.cancel();
        } else {
            save_settings(
                &fixture.service.profile_root,
                &json!({"addressEnabled":false}),
            )
            .unwrap();
        }
        notifications::deliver_one(&fixture.service).await;
        assert!(received.try_recv().is_err());
        assert!(
            ledger(&fixture)
                .as_object()
                .unwrap()
                .values()
                .all(|r| r["cancelled"] == true)
        );
    }
}

#[tokio::test]
async fn system_security_mutes_old_blocks_and_rechecks_unblock_across_restart() {
    let mut fixture = api_fixture(None);
    durable(&mut fixture);
    let (url, _, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    let first = block(&fixture).await;
    system::poll(&fixture.service).await;
    assert!(!ledger(&fixture).to_string().contains("192.0.2"));
    save_settings(
        &fixture.service.profile_root,
        &json!({"securityEnabled":false}),
    )
    .unwrap();
    notifications::deliver_one(&fixture.service).await;
    assert!(received.try_recv().is_err());
    save_settings(
        &fixture.service.profile_root,
        &json!({"securityEnabled":true}),
    )
    .unwrap();
    durable(&mut fixture);
    assert_eq!(
        fixture.service.auth.notification_blocks().unwrap()[0].id,
        first
    );
    system::poll(&fixture.service).await;
    assert!(!notifications::deliver_one(&fixture.service).await);
    fixture
        .service
        .auth
        .manage(AuthDevicesCommand::Unblock {
            ip: "192.0.2.10".parse().unwrap(),
        })
        .unwrap();
    let second = block(&fixture).await;
    assert_ne!(first, second);
    system::poll(&fixture.service).await;
    system::poll(&fixture.service).await;
    assert_eq!(ledger(&fixture).as_object().unwrap().len(), 2);
    notifications::deliver_one(&fixture.service).await;
    let (_, body) = received.try_recv().unwrap();
    assert!(body.contains("192.0.2.10"));
    assert!(body.contains("5 次"));
    assert!(!body.contains("wrong-password"));
    system::poll(&fixture.service).await;
    assert!(!notifications::deliver_one(&fixture.service).await);
    assert!(received.try_recv().is_err());
    fixture
        .service
        .auth
        .manage(AuthDevicesCommand::Unblock {
            ip: "192.0.2.10".parse().unwrap(),
        })
        .unwrap();
    block(&fixture).await;
    system::poll(&fixture.service).await;
    fixture
        .service
        .auth
        .manage(AuthDevicesCommand::Unblock {
            ip: "192.0.2.10".parse().unwrap(),
        })
        .unwrap();
    notifications::deliver_one(&fixture.service).await;
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn system_security_requires_committed_auth_and_readable_mute_state() {
    let mut fixture = api_fixture(None);
    durable(&mut fixture);
    let (url, _, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    for _ in 0..4 {
        assert!(
            !fixture
                .service
                .auth
                .password(
                    fixture.service.profile.clone(),
                    "admin".into(),
                    "wrong".into(),
                    "192.0.2.10".parse().unwrap()
                )
                .await
                .unwrap()
        );
    }
    let db = rusqlite::Connection::open(fixture.service.profile_root.join("auth-state.sqlite3"))
        .unwrap();
    db.execute_batch("CREATE TRIGGER fail_block BEFORE UPDATE ON auth_state BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(
        fixture
            .service
            .auth
            .password(
                fixture.service.profile.clone(),
                "admin".into(),
                "wrong".into(),
                "192.0.2.10".parse().unwrap()
            )
            .await
            .is_err()
    );
    assert!(
        fixture
            .service
            .auth
            .notification_blocks()
            .unwrap()
            .is_empty()
    );
    system::poll(&fixture.service).await;
    assert_eq!(ledger(&fixture), json!({}));
    db.execute_batch("DROP TRIGGER fail_block").unwrap();
    block(&fixture).await;
    let state = fixture
        .service
        .profile_root
        .join("notification-system-state.json");
    std::fs::write(&state, b"broken-state").unwrap();
    system::poll(&fixture.service).await;
    assert_eq!(ledger(&fixture), json!({}));
    assert_eq!(std::fs::read(&state).unwrap(), b"broken-state");
    std::fs::remove_file(&state).unwrap();
    system::poll(&fixture.service).await;
    std::fs::write(&state, b"broken-state").unwrap();
    assert!(notifications::deliver_one(&fixture.service).await);
    assert!(received.try_recv().is_err());
    assert_eq!(std::fs::read(&state).unwrap(), b"broken-state");
}

#[tokio::test]
async fn system_webhooks_keep_event_identity_count_and_current_gateway_name() {
    let mut fixture = api_fixture(None);
    durable(&mut fixture);
    let (url, _, mut received, _receiver) = receiver().await;
    save_settings(&fixture.service.profile_root, &json!({
        "webhookEnabled":true,"webhookUrl":format!("{url}/fixture"),
        "webhookBodyTemplate":"{\"event\":\"{{event}}\",\"id\":\"{{event_id}}\",\"host\":\"{{host}}\",\"count\":\"{{count}}\",\"body\":\"{{body}}\",\"url\":\"{{url}}\"}",
        "addressName":"当前名称"
    })).unwrap();
    block(&fixture).await;
    system::poll(&fixture.service).await;
    notifications::deliver_one(&fixture.service).await;
    let (_, body) = received.try_recv().unwrap();
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(value["event"], "security.ip_blocked");
    assert_eq!(value["host"], "当前名称");
    assert_eq!(value["count"], "5");
    assert_eq!(value["url"], "");
    assert_eq!(value["id"].as_str().unwrap().len(), 64);
}

#[tokio::test]
async fn system_active_receipts_survive_chat_history_trimming_without_resending() {
    let mut fixture = api_fixture(None);
    durable(&mut fixture);
    let (url, _, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    block(&fixture).await;
    system::poll(&fixture.service).await;
    notifications::deliver_one(&fixture.service).await;
    assert!(received.try_recv().unwrap().1.contains("192.0.2.10"));
    let mut value = ledger(&fixture);
    for record in value.as_object_mut().unwrap().values_mut() {
        record["time"] = json!(0);
    }
    for index in 0..5100 {
        value.as_object_mut().unwrap().insert(
            format!("historical-{index}"),
            json!({"delivered":true,"time":100 + index,"host":"local"}),
        );
    }
    write_json(
        &fixture
            .service
            .profile_root
            .join("notification-delivery.json"),
        &value,
    )
    .unwrap();
    let _gateway = serve(&mut fixture, true).await;
    system::poll(&fixture.service).await;
    let value = ledger(&fixture);
    assert_eq!(value.as_object().unwrap().len(), 4002);
    assert!(
        value
            .as_object()
            .unwrap()
            .values()
            .any(|r| r["host"] == system::SECURITY_HOST && r["delivered"] == true)
    );
    notifications::deliver_one(&fixture.service).await;
    assert!(received.try_recv().unwrap().1.contains("已启动"));
    system::poll(&fixture.service).await;
    assert!(!notifications::deliver_one(&fixture.service).await);
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn system_security_keeps_observed_mutes_when_persistence_is_temporarily_unavailable() {
    let mut fixture = api_fixture(None);
    durable(&mut fixture);
    let (url, _, mut received, _receiver) = receiver().await;
    configure(&fixture, &url);
    block(&fixture).await;
    system::poll(&fixture.service).await;
    let state = fixture
        .service
        .profile_root
        .join("notification-system-state.json");
    std::fs::create_dir(&state).unwrap();
    save_settings(
        &fixture.service.profile_root,
        &json!({"securityEnabled":false}),
    )
    .unwrap();
    assert!(notifications::deliver_one(&fixture.service).await);
    save_settings(
        &fixture.service.profile_root,
        &json!({"securityEnabled":true}),
    )
    .unwrap();
    std::fs::remove_dir(&state).unwrap();
    system::poll(&fixture.service).await;
    rewrite(&fixture, |r| r["next"] = json!(0));
    notifications::deliver_one(&fixture.service).await;
    assert!(received.try_recv().is_err());
    assert!(
        ledger(&fixture)
            .as_object()
            .unwrap()
            .values()
            .all(|r| r["cancelled"] == true)
    );
    assert_eq!(
        read_json(&state, json!({})).unwrap()["blocks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
