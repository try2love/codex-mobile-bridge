use super::*;

#[tokio::test]
async fn release_is_local_authenticated_and_never_discovers_or_attaches_a_thread() {
    let mut fixture = api_fixture(None);
    let path = "/api/cli-connections";
    for (logged_in, status) in [
        (false, StatusCode::UNAUTHORIZED),
        (true, StatusCode::FORBIDDEN),
    ] {
        let (actual, _, _) = raw_request(
            &fixture,
            Method::POST,
            path,
            &[("origin", "http://127.0.0.1:18765")],
            logged_in,
        )
        .await;
        assert_eq!(actual, status);
    }
    let id = Uuid::new_v4();
    seed_codex_history(&fixture, id);
    let read = api_request(&fixture, Method::GET, path, Value::Null).await;
    assert_eq!(
        read,
        (StatusCode::OK, json!({"connections":[],"operations":[]}))
    );
    let request = json!({"id":Uuid::new_v4(),"mode":"wait","connections":[id]});
    assert_eq!(
        api_request(&fixture, Method::POST, path, request.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    for mode in ["force", "scopeWait", "unload", "scopeForce"] {
        let mut body = request.clone();
        body["mode"] = json!(mode);
        assert_eq!(
            api_request(&fixture, Method::POST, path, body).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            "/api/cli-connections?host=ssh",
            Value::Null
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert!(fixture.service.live_sessions.read().await.is_empty());
    let key = format!("claude:{}", Uuid::new_v4());
    let claude = json!({"id":Uuid::new_v4(),"mode":"stop","connections":[key]});
    assert_eq!(
        api_request(&fixture, Method::POST, path, claude.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let mixed = json!({"id":Uuid::new_v4(),"mode":"wait","connections":[id,key]});
    assert_eq!(
        api_request(&fixture, Method::POST, path, mixed).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let service = Arc::get_mut(&mut fixture.service).unwrap();
    service.claude_controls.enable_for_test();
    service
        .codex_enabled
        .store(false, std::sync::atomic::Ordering::Release);
    assert_eq!(
        api_request(&fixture, Method::GET, path, Value::Null).await,
        read
    );
    assert_eq!(
        api_request(&fixture, Method::POST, path, claude.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_request(&fixture, Method::POST, path, request.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::POST, path, claude).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::GET, path, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, path, request).await.0,
        StatusCode::FORBIDDEN
    );
}
