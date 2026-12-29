use super::*;

#[tokio::test]
async fn prediction_requires_local_login_csrf_explicit_sampling_and_a_live_cli() {
    let mut fixture = api_fixture(None);
    let id = Uuid::new_v4();
    seed_codex_history(&fixture, id);
    let path = format!("/api/sessions/{id}/prediction?host=local");
    let body = json!({"generate":true,"predictionId":"1".repeat(24),"sourceTurnId":"t1",
        "options":{"mode":"custom","account":"a","prompt":"test"}});
    let (status, _, _) = raw_request(
        &fixture,
        Method::POST,
        &path,
        &[("origin", "http://127.0.0.1:18765")],
        false,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = raw_request(
        &fixture,
        Method::POST,
        &path,
        &[("origin", "http://127.0.0.1:18765")],
        true,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    assert_eq!(
        api_request(&fixture, Method::GET, &path, Value::Null)
            .await
            .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    for suffix in ["", "/timeline?limit=2", "/poll", "/sync?host=local"] {
        let (status, data) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{id}{suffix}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{data}");
        assert!(!data.to_string().contains("composerPrediction"));
    }
    assert_eq!(
        api_request(&fixture, Method::POST, &path, body.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    for query in [
        "host=ssh",
        "host=wsl",
        "entry=other",
        "host=local&host=local",
        "cwd=.",
    ] {
        let url = format!("/api/sessions/{id}/prediction?{query}");
        assert_eq!(
            api_request(&fixture, Method::POST, &url, body.clone())
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    for (key, value) in [
        ("generate", json!(false)),
        ("predictionId", json!("")),
        ("sourceTurnId", json!("")),
    ] {
        let mut invalid = body.clone();
        invalid[key] = value;
        assert_eq!(
            api_request(&fixture, Method::POST, &path, invalid).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    for key in [
        "threadSource",
        "apiKey",
        "baseUrl",
        "messages",
        "disableMcp",
        "expectedTurnId",
    ] {
        let mut invalid = body.clone();
        invalid["options"][key] = json!("override");
        assert_eq!(
            api_request(&fixture, Method::POST, &path, invalid).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert!(fixture.service.live_sessions.read().await.is_empty());
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::POST, &path, body).await.0,
        StatusCode::FORBIDDEN
    );
}
