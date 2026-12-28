use super::*;

#[tokio::test]
async fn activity_projects_only_listed_local_threads_without_loading_or_resuming() {
    let fixture = api_fixture(None);
    let id = Uuid::new_v4();
    seed_codex_history(&fixture, id);
    let home = &fixture.service.profile.codex_home;
    std::fs::remove_file(home.join("sessions").join(format!("{id}.jsonl"))).unwrap();
    let query = json!({"hosts":{"local":[Uuid::new_v4(), id, id]}});
    let (status, value) = api_request(&fixture, Method::POST, "/api/activity", query.clone()).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        value,
        json!({"sessions":[{"id":id,"host":"local","recency":1000,
        "status":"unknown","connected":false,"turnId":null,"turnStatus":null}]})
    );
    assert!(fixture.service.live_sessions.read().await.is_empty());
    for body in [
        json!({"hosts":{"remote":[id]}}),
        json!({"hosts":{"local":[id],"wsl:other":[id]}}),
        json!({"hosts":{"local":[Uuid::nil()]}}),
        json!({"hosts":{"local":vec![id;501]}}),
        json!({"hosts":{"local":[id]},"activate":true}),
    ] {
        assert!(
            api_request(&fixture, Method::POST, "/api/activity", body)
                .await
                .0
                .is_client_error()
        );
    }
    assert_eq!(
        api_request(
            &fixture,
            Method::POST,
            "/api/activity?host=remote",
            query.clone()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    fixture.service.set_codex_enabled(false).await.unwrap();
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/activity", query)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn activity_requires_authentication_and_csrf_even_for_read_only_status() {
    let fixture = api_fixture(None);
    for (cookie, expected) in [
        ("", StatusCode::UNAUTHORIZED),
        (fixture.cookie.as_str(), StatusCode::FORBIDDEN),
    ] {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/activity")
            .header("host", "127.0.0.1:18765")
            .header("origin", "http://127.0.0.1:18765")
            .header("content-type", "application/json")
            .header("cookie", cookie)
            .body(Body::from(json!({"hosts":{"local":[]}}).to_string()))
            .unwrap();
        let response = router(fixture.service.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
}
