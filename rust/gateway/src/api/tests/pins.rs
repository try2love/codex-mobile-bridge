use super::*;

#[tokio::test]
async fn pin_order_precedes_pagination_without_changing_project_order_or_native_state() {
    let mut fixture = api_fixture(None);
    let thread = Uuid::from_u128(1);
    seed_codex_history(&fixture, thread);
    let home = &fixture.service.profile.codex_home;
    let db = rusqlite::Connection::open(home.join("state_fixture.sqlite")).unwrap();
    for n in 2..=105 {
        db.execute(
            "INSERT INTO threads SELECT ?1,cwd,0,rollout_path,?2,'newer','cli','openai'
             FROM threads WHERE id=?3",
            rusqlite::params![Uuid::from_u128(n).to_string(), n as i64, thread.to_string()],
        )
        .unwrap();
    }
    let url = format!("/api/sessions/{thread}/pin?host=local");
    let client = Uuid::new_v4();
    let desired = json!({"clientId":client,"revision":4,"pinned":true});
    let csrf = std::mem::take(&mut fixture.csrf);
    assert_eq!(
        api_request(&fixture, Method::POST, &url, desired.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    fixture.csrf = csrf;
    for body in [
        json!({"clientId":client,"pinned":true}),
        json!({"clientId":client,"revision":0,"pinned":true}),
        json!({"clientId":client,"revision":1,"pinned":true,"path":"injected"}),
    ] {
        assert_eq!(
            api_request(&fixture, Method::POST, &url, body).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert!(!fixture.service.pins.path().exists());
    let mut updates = fixture.service.updates.subscribe_session_invalidations();
    let (status, result) = api_request(&fixture, Method::POST, &url, desired).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result,
        json!({"id":thread,"clientId":client,"revision":4,"bridgePinned":true,"host":"local"})
    );
    assert!(matches!(
        updates.try_recv(),
        Ok(crate::updates::Invalidation::List(
            super::super::pins::Provider::Codex
        ))
    ));
    let stale = json!({"clientId":client,"revision":3,"pinned":false});
    assert_eq!(
        api_request(&fixture, Method::POST, &url, stale).await.1,
        result
    );
    assert!(fixture.fake.state.lock().unwrap().methods.is_empty());
    let list = "/api/sessions?scope=host&host=local&source=cli&order=recent";
    let (status, page) = api_request(&fixture, Method::GET, list, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["sessions"].as_array().unwrap().len(), 100);
    assert_eq!(page["sessions"][0]["id"], thread.to_string());
    assert_eq!(page["sessions"][0]["bridgePinned"], true);
    assert_eq!(page["hasMore"], true);
    let (_, more) = api_request(
        &fixture,
        Method::GET,
        &format!("{list}&offset=100"),
        Value::Null,
    )
    .await;
    assert_eq!(more["sessions"].as_array().unwrap().len(), 105);
    assert_eq!(more["sessions"][0]["id"], thread.to_string());
    assert_eq!(more["hasMore"], false);
    for query in [list.replace("recent", "project"), format!("{list}&q=newer")] {
        let (_, page) = api_request(&fixture, Method::GET, &query, Value::Null).await;
        assert_eq!(page["sessions"][0]["id"], Uuid::from_u128(105).to_string());
        assert_eq!(page["sessions"][0]["bridgePinned"], false);
    }
    let (_, second) = api_request(
        &fixture,
        Method::GET,
        "/api/sessions?offset=100",
        Value::Null,
    )
    .await;
    assert_eq!(second["sessions"].as_array().unwrap().len(), 5);
    assert_eq!(second["sessions"][4]["bridgePinned"], true);
}

#[tokio::test]
async fn pin_targets_do_not_cross_ssh_hosts_providers_or_disabled_bindings() {
    let fixture = api_fixture_with_remote(None);
    seed_managed_ssh_hosts(
        &fixture,
        json!([
            {"hostId":"remote:one","alias":"alice@build.example","displayName":"Build"},
            {"hostId":"remote:two","alias":"bob@build.example","displayName":"Test"}
        ]),
    );
    let thread = FakeRemoteLibrary::session().id;
    seed_codex_history(&fixture, thread);
    let pin = format!("/api/sessions/{thread}/pin?host=");
    let client = Uuid::new_v4();
    let desired = json!({"clientId":client,"revision":1,"pinned":true});
    assert_eq!(
        api_request(
            &fixture,
            Method::POST,
            &format!("{pin}unknown"),
            desired.clone()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, result) = api_request(
        &fixture,
        Method::POST,
        &format!("{pin}remote%3Aone"),
        desired,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["host"], "remote:one");
    assert!(
        fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .calls
            .lock()
            .unwrap()
            .is_empty()
    );
    for (host, expected) in [
        ("local", false),
        ("remote%3Aone", true),
        ("remote%3Atwo", false),
    ] {
        let uri = format!("/api/sessions?scope=host&order=recent&host={host}");
        let (status, page) = api_request(&fixture, Method::GET, &uri, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["sessions"][0]["bridgePinned"], expected, "{host}");
    }
    let id = fixture.service.claude.session_id(thread).unwrap();
    let claude = json!({"sessionId":id,"clientId":client,"revision":1,"pinned":true});
    let (status, result) = api_request(
        &fixture,
        Method::POST,
        "/api/desktop-sessions/claude/pin",
        claude,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["id"], id);
    let disabled = json!({"sessionId":Uuid::new_v5(&thread,b"native"),"pinned":true});
    for provider in ["deepseek", "antigravity", "zcode"] {
        let uri = format!("/api/desktop-sessions/{provider}/pin");
        assert_eq!(
            api_request(&fixture, Method::POST, &uri, disabled.clone())
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
}
