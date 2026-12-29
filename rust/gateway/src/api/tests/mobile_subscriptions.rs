use super::*;
use tokio::time::timeout;

const HOST: &str = "127.0.0.1:18765";
const ORIGIN: &str = "http://127.0.0.1:18765";
const CHANGED: &[u8] = b"data: changed\n\n";

fn subscription(fixture: &ApiFixture) -> axum::http::request::Builder {
    Request::builder()
        .uri("/api/updates")
        .header(header::HOST, HOST)
        .header(header::COOKIE, &fixture.cookie)
}

async fn next_signal(stream: &mut axum::body::BodyDataStream) -> Option<Bytes> {
    timeout(Duration::from_secs(2), stream.next())
        .await
        .expect("mobile stream stalled")
        .transpose()
        .unwrap()
}

#[tokio::test]
async fn native_stream_rejects_invalid_handshakes_and_shares_web_capacity() {
    let fixture = api_fixture(None);
    let routes = router(fixture.service.clone());
    let (_, auth) = api_request(&fixture, Method::GET, "/api/auth", Value::Null).await;
    assert_eq!(auth["notifications"], true);
    assert_eq!(auth["sessionSync"]["version"], 1);
    assert_eq!(auth["trustedDevice"], false);
    let anonymous_auth = Request::builder()
        .uri("/api/auth")
        .header(header::HOST, HOST)
        .body(Body::empty())
        .unwrap();
    let response = routes.clone().oneshot(anonymous_auth).await.unwrap();
    let value: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    for key in [
        "sessionSync",
        "listCacheIdentity",
        "draftIdentity",
        "displayPreferences",
    ] {
        assert!(value.get(key).is_none());
    }
    let anonymous = Request::builder()
        .uri("/api/updates")
        .header(header::HOST, HOST);
    let bad_origin = subscription(&fixture).header(header::ORIGIN, "http://unrelated.invalid");
    let invalid_ws =
        subscription(&fixture).header(header::SEC_WEBSOCKET_PROTOCOL, "bridge.updates.v1");
    let missing_csrf = subscription(&fixture)
        .method(Method::POST)
        .header(header::ORIGIN, ORIGIN);
    for (request, status) in [
        (anonymous, StatusCode::UNAUTHORIZED),
        (bad_origin, StatusCode::FORBIDDEN),
        (missing_csrf, StatusCode::FORBIDDEN),
        (
            subscription(&fixture).uri("/api/updates?topic=notifications"),
            StatusCode::BAD_REQUEST,
        ),
        (
            subscription(&fixture).header(header::CONTENT_LENGTH, "1"),
            StatusCode::BAD_REQUEST,
        ),
        (
            subscription(&fixture).method(Method::HEAD),
            StatusCode::METHOD_NOT_ALLOWED,
        ),
    ] {
        let response = routes
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
    let response = routes
        .clone()
        .oneshot(invalid_ws.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert!(response.status().is_client_error());
    let mut subscriptions = Vec::new();
    for _ in 0..32 {
        let request = subscription(&fixture).body(Body::empty()).unwrap();
        let response = routes.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        subscriptions.push(response);
    }
    let web = || {
        subscription(&fixture)
            .method(Method::POST)
            .header(header::ORIGIN, ORIGIN)
            .header("x-csrf-token", &fixture.csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"specs":[{"kind":"clients"}]}).to_string(),
            ))
            .unwrap()
    };
    assert_eq!(
        routes.clone().oneshot(web()).await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    subscriptions.pop();
    let response = routes.oneshot(web()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let signal = next_signal(&mut stream).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&signal[6..]).unwrap()["changed"],
        json!([0])
    );
    fixture.service.shutdown.cancel();
    let mut native = subscriptions.pop().unwrap().into_body().into_data_stream();
    assert!(next_signal(&mut native).await.is_none());
}

#[tokio::test]
async fn native_stream_and_long_poll_follow_commits_policy_and_revocation() {
    let fixture = api_fixture(None);
    let request = subscription(&fixture)
        .header(header::ORIGIN, ORIGIN)
        .body(Body::empty())
        .unwrap();
    let response = router(fixture.service.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut stream = response.into_body().into_data_stream();
    assert_eq!(next_signal(&mut stream).await.unwrap(), CHANGED);
    let inbox = "/api/mobile/events";
    let (_, first) = api_request(&fixture, Method::GET, inbox, Value::Null).await;
    assert_eq!(first["cursor"], 0);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let completion = json!({"method":"turn/completed", "params":{"threadId":thread, "turn":{"id":"one","items":[],"status":"completed"}}});
    crate::notifications::on_codex_event(fixture.service.clone(), thread, &completion);
    assert_eq!(next_signal(&mut stream).await.unwrap(), CHANGED);
    let (_, second) = api_request(&fixture, Method::GET, inbox, Value::Null).await;
    assert_eq!(first["streamId"], second["streamId"]);
    assert_eq!(second["unread"]["codex"], 1);
    for endpoint in ["timeline", "conversation", "changes"] {
        let url = format!("/api/sessions/{thread}/{endpoint}?host=local");
        let (status, page) = api_request(&fixture, Method::GET, &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{endpoint} {page}");
        assert_eq!(
            page["meta"]["notificationRead"],
            json!({"streamId":first["streamId"],"cursor":1,"host":"local","threadId":thread})
        );
    }
    crate::notifications::on_codex_event(fixture.service.clone(), thread, &completion);
    assert!(
        timeout(Duration::from_millis(50), stream.next())
            .await
            .is_err()
    );

    let poll_uri = |value: &Value| {
        format!(
            "{inbox}?after=1&wait=60&streamId={}&revision={}",
            value["streamId"].as_str().unwrap(),
            value["revision"].as_str().unwrap()
        )
    };
    let wait = poll_uri(&second);
    let poll = api_request(&fixture, Method::GET, &wait, Value::Null);
    tokio::pin!(poll);
    assert!(
        timeout(Duration::from_millis(100), &mut poll)
            .await
            .is_err()
    );
    let (status, _) = api_request(
        &fixture,
        Method::POST,
        "/api/notifications/defaults",
        json!({"requests":true,"completion":false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_signal(&mut stream).await.unwrap(), CHANGED);
    let (status, hidden) = timeout(Duration::from_secs(2), poll).await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hidden["unread"]["codex"], 0);
    assert_eq!(hidden["cursor"], 1);
    assert_ne!(hidden["revision"], second["revision"]);
    let (_, hidden) = api_request(&fixture, Method::GET, inbox, Value::Null).await;
    assert_eq!(hidden["events"], json!([]));
    assert_eq!(hidden["summary"], json!([]));
    let (status, _) = api_request(
        &fixture,
        Method::POST,
        "/api/notifications/defaults",
        json!({"requests":true,"completion":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_signal(&mut stream).await.unwrap(), CHANGED);
    let mark = json!({"provider":"all","streamId":first["streamId"],"through":1});
    let (status, seen) = api_request(
        &fixture,
        Method::POST,
        "/api/mobile/events/read",
        mark.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(seen["unread"]["codex"], 0);
    assert_eq!(next_signal(&mut stream).await.unwrap(), CHANGED);
    let (status, _) = api_request(&fixture, Method::POST, "/api/mobile/events/read", mark).await;
    assert_eq!(status, StatusCode::OK);
    let wait = poll_uri(&seen);
    let poll = api_request(&fixture, Method::GET, &wait, Value::Null);
    tokio::pin!(poll);
    assert!(
        timeout(Duration::from_millis(100), &mut poll)
            .await
            .is_err()
    );
    assert!(
        timeout(Duration::from_millis(50), stream.next())
            .await
            .is_err()
    );
    let (status, _) = api_request(&fixture, Method::POST, "/api/logout", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(next_signal(&mut stream).await.is_none());
    assert_eq!(
        timeout(Duration::from_secs(2), poll).await.unwrap().0,
        StatusCode::UNAUTHORIZED
    );
}
