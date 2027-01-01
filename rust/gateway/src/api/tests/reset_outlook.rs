use super::*;
use crate::{accounts::outlook, notifications};

#[tokio::test]
async fn reset_outlook_uses_authenticated_preferences_and_independent_watch_baselines() {
    let fixture = api_fixture(None);
    let gemini = "/api/accounts/gemini-reset";
    for path in [
        gemini,
        "/api/accounts/reset-dynamic",
        "/api/accounts/reminders",
    ] {
        for (login, expected) in [
            (false, StatusCode::UNAUTHORIZED),
            (true, StatusCode::FORBIDDEN),
        ] {
            let (status, _, _) = raw_request(
                &fixture,
                Method::POST,
                path,
                &[("origin", "http://127.0.0.1:18765")],
                login,
            )
            .await;
            assert_eq!(status, expected);
        }
    }
    let (status, _, _) = raw_request(&fixture, Method::GET, gemini, &[], false).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            "/api/accounts/gemini-reset?check=refresh",
            Value::Null
        )
        .await,
        (StatusCode::OK, json!({"enabled":false}))
    );
    for (path, body) in [
        (gemini, json!({"enabled":true,"reminder":true})),
        (gemini, json!({"reminder":true})),
        (gemini, json!({"enabled":true,"url":"https://invalid"})),
        (
            "/api/accounts/gemini-reset?check=open",
            json!({"enabled":true}),
        ),
        (
            "/api/accounts/reset-dynamic",
            json!({"enabled":true,"apiKey":"invalid"}),
        ),
        (
            "/api/accounts/reminders",
            json!({"preferences":{"globalReset":true,"autoContinue":true}}),
        ),
        (
            "/api/accounts/reminders",
            json!({"preferences":{"globalReset":true,"globalResetSignal":false}}),
        ),
    ] {
        assert!(
            api_request(&fixture, Method::POST, path, body)
                .await
                .0
                .is_client_error()
        );
    }
    let directory = &fixture.service.directory;
    assert_eq!(
        directory.reset_settings().unwrap(),
        bridge_storage::ResetSettings::default()
    );
    let post = |data| api_request(&fixture, Method::POST, gemini, data);
    let (status, card) = post(json!({"enabled":true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(card["refresh"]["id"], 0);
    assert_eq!(card["reminder"], false);
    let (status, card) = post(json!({"reminder":true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(card["reminder"], true);
    let before = directory.reset_settings().unwrap();
    assert!(!before.codex.enabled && before.gemini.since > 0.0);
    assert_eq!(
        post(json!({"enabled":false})).await.1,
        json!({"enabled":false})
    );
    assert!(outlook::pending(&fixture.service, None).await.is_empty());
    tokio::time::sleep(Duration::from_millis(15)).await;
    post(json!({"enabled":true})).await;
    let after = directory.reset_settings().unwrap();
    assert!(after.gemini.since > before.gemini.since && after.gemini.reminder);
    *fixture.service.outlook.lock().await = outlook::Outlook::open(directory);
    let (_, card) = api_request(&fixture, Method::GET, gemini, Value::Null).await;
    assert_eq!(card["reminder"], true);
    assert_eq!(card["refresh"]["id"], 0);
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn reset_outlook_deduplicates_per_destination_and_rechecks_before_delivery() {
    let fixture = api_fixture(None);
    let service = &fixture.service;
    bridge_providers::notifications::save_settings(
        &service.profile_root,
        &json!({
            "enabled":true,"server":"http://127.0.0.1:1","topic":"fixture","token":"private-fixture"
        }),
    )
    .unwrap();
    for _ in 0..2 {
        notifications::queue_reset(
            service,
            outlook::Notice {
                kind: "globalReset",
                id: "1234".into(),
                title: "notice",
                body: "untrusted content".into(),
            },
        )
        .await;
    }
    let ledger = || -> Value {
        serde_json::from_slice(
            &std::fs::read(service.profile_root.join("notification-delivery.json")).unwrap(),
        )
        .unwrap()
    };
    let initial = ledger();
    assert_eq!(initial.as_object().unwrap().len(), 1);
    assert!(!initial.to_string().contains("private-fixture"));
    assert!(!initial.to_string().contains("untrusted content"));
    notifications::deliver_one(service).await;
    assert_eq!(
        ledger().as_object().unwrap().values().next().unwrap()["cancelled"],
        true
    );
}
