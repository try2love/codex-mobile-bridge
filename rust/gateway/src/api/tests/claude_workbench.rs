use super::*;

const BASE: &str = "/api/desktop-sessions/claude";

#[tokio::test]
async fn claude_control_is_opt_in_local_authenticated_and_csrf_protected() {
    let mut fixture = api_fixture(None);
    let session = format!("claude:fixture:{}", Uuid::new_v4());
    let body = json!({"sessionId":session,"id":Uuid::new_v4(),"expectedState":"a".repeat(64)});
    let catalog = format!("{BASE}/catalog?sessionId={session}&section=models");
    assert_eq!(
        api_request(&fixture, Method::GET, &catalog, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    for action in [
        "resume", "send", "respond", "stop", "settings", "rename", "compact",
    ] {
        let path = format!("{BASE}/{action}");
        let (status, _) = api_request(&fixture, Method::POST, &path, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let headers = [("origin", "http://127.0.0.1:18765")];
        let (status, ..) = raw_request(&fixture, Method::POST, &path, &headers, false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, ..) = raw_request(&fixture, Method::POST, &path, &headers, true).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let upload = format!(
        "{BASE}/uploads?sessionId={session}&id={}&name=draft.txt",
        Uuid::new_v4()
    );
    let headers = [("origin", "http://127.0.0.1:18765")];
    for (logged_in, expected) in [
        (false, StatusCode::UNAUTHORIZED),
        (true, StatusCode::FORBIDDEN),
    ] {
        let (status, ..) = raw_request(&fixture, Method::POST, &upload, &headers, logged_in).await;
        assert_eq!(status, expected);
    }
    let gateway = Arc::get_mut(&mut fixture.service).unwrap();
    gateway.local_management = false;
    gateway.claude_controls.enable_for_test();
    assert_eq!(
        api_request(&fixture, Method::GET, &catalog, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let path = format!("{BASE}/resume");
    let (status, _) = api_request(&fixture, Method::POST, &path, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let (status, _) = api_request(&fixture, Method::POST, &upload, json!("draft")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for fields in [
        json!({"attachments":[{"path":"/other"}]}),
        json!({"attachments":vec![Uuid::new_v4(); 10], "references":[{"path":"src", "absolutePath":"/src"}]}),
        json!({"images":[{"type":"image","source":"direct"}]}),
    ] {
        let mut send = body.clone();
        send["text"] = json!("hello");
        send["mode"] = json!("send");
        send.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let (status, _) = api_request(&fixture, Method::POST, &format!("{BASE}/send"), send).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let mut command = body.clone();
    command["text"] = json!("/compact");
    command["mode"] = json!("send");
    for action in ["compact", "send"] {
        assert_eq!(
            api_request(
                &fixture,
                Method::POST,
                &format!("{BASE}/{action}"),
                command.clone()
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        api_request(&fixture, Method::GET, &catalog, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let mut settings = body.clone();
    settings["model"] = json!("default");
    settings["modelCatalogIdentity"] = json!("a".repeat(64));
    settings["permissionMode"] = json!("bypassPermissions");
    assert_eq!(
        api_request(
            &fixture,
            Method::POST,
            &format!("{BASE}/settings"),
            settings
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut rename = body.clone();
    rename["title"] = json!("title");
    rename["cwd"] = json!("/other");
    assert_eq!(
        api_request(&fixture, Method::POST, &format!("{BASE}/rename"), rename)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let mut remote = body.clone();
    remote["sessionId"] = json!(format!(
        "claude:remote-{}:{}",
        "c".repeat(64),
        Uuid::new_v4()
    ));
    assert_eq!(
        api_request(
            &fixture,
            Method::POST,
            &format!("{BASE}/compact"),
            remote.clone()
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, _) = api_request(
        &fixture,
        Method::POST,
        &format!("{BASE}/rename"),
        remote.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = api_request(&fixture, Method::POST, &path, remote).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut forged = body.clone();
    forged["cwd"] = json!("/other");
    let (status, _) = api_request(&fixture, Method::POST, &path, forged).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) =
        api_request(&fixture, Method::POST, &format!("{path}?entry=other"), body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn claude_prediction_requires_an_authenticated_local_owner_and_never_samples() {
    let mut fixture = api_fixture(None);
    let path = format!("{BASE}/prediction");
    let mut body = json!({"sessionId":format!("claude:fixture:{}", Uuid::new_v4()),
        "sourceTurnId":"a".repeat(32), "predictionId":"b".repeat(24), "generate":false});
    let headers = [("origin", "http://127.0.0.1:18765")];
    assert_eq!(
        raw_request(&fixture, Method::POST, &path, &headers, false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        raw_request(&fixture, Method::POST, &path, &headers, true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, &path, body.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let gateway = Arc::get_mut(&mut fixture.service).unwrap();
    gateway.claude_controls.enable_for_test();
    gateway.local_management = false;
    assert_eq!(
        api_request(&fixture, Method::POST, &path, body.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let post = |body| api_request(&fixture, Method::POST, &path, body);
    assert_eq!(post(body.clone()).await.0, StatusCode::CONFLICT);
    let mut extra = body.clone();
    extra["text"] = json!("untrusted");
    assert!(post(extra).await.0.is_client_error());
    body["generate"] = json!(true);
    assert_eq!(post(body.clone()).await.0, StatusCode::FORBIDDEN);
    body["generate"] = json!(false);
    body["sessionId"] = json!(format!(
        "claude:remote-{}:{}",
        "c".repeat(64),
        Uuid::new_v4()
    ));
    assert_eq!(post(body).await.0, StatusCode::FORBIDDEN);
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn claude_creation_requires_local_management_and_rejects_browser_targets() {
    let mut fixture = api_fixture(None);
    let create = format!("{BASE}/create");
    let projects = format!("{BASE}/projects");
    let models = format!(
        "{BASE}/create-models?environment=cli&projectKey={}",
        "a".repeat(64)
    );
    let draft = json!({"id":Uuid::new_v4(),"sessionId":null,"environment":"cli",
        "firstMessage":"initial","projectKey":"a".repeat(64),"model":"sonnet",
        "manualModel":true,"modelCatalogIdentity":"b".repeat(64)});
    for path in [&projects, &models] {
        assert_eq!(
            raw_request(&fixture, Method::GET, path, &[], false).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            api_request(&fixture, Method::GET, path, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    let headers = [("origin", "http://127.0.0.1:18765")];
    assert_eq!(
        raw_request(&fixture, Method::POST, &create, &headers, true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, &create, draft.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let gateway = Arc::get_mut(&mut fixture.service).unwrap();
    gateway.claude_controls.enable_for_test();
    gateway.local_management = false;
    for path in [&projects, &models] {
        assert_eq!(
            api_request(&fixture, Method::GET, path, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        api_request(&fixture, Method::POST, &create, draft.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    for field in [
        "host",
        "entry",
        "cwd",
        "permissionMode",
        "executable",
        "expectedState",
        "sessionId",
    ] {
        let mut forged = draft.clone();
        forged[field] = json!("other");
        assert_eq!(
            api_request(&fixture, Method::POST, &create, forged).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}"
        );
    }
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            &format!("{projects}?host=ssh"),
            Value::Null
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            &format!("{models}&path=/tmp"),
            Value::Null
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut other = draft.clone();
    other["environment"] = json!("ssh");
    assert_eq!(
        api_request(&fixture, Method::POST, &create, other).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api_request(&fixture, Method::POST, &create, draft).await.0,
        StatusCode::CONFLICT
    );
}
