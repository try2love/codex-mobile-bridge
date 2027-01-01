use super::*;

fn command_url(thread: Uuid) -> String {
    url(thread).replace("mode=pty", "mode=command")
}

#[tokio::test]
async fn remote_command_receipts_bind_content_directory_and_mode_and_stop_preserves_cursor() {
    let (f, factory) = fixture();
    let thread = Uuid::new_v4();
    let url = command_url(thread);
    let (status, info) = api_request(&f, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{info}");
    assert_eq!(info["mode"], "command");
    let id = Uuid::new_v4();
    let start = json!({"action":"start","id":id,"command":"fixture command","directory":"project"});
    for _ in 0..2 {
        let (status, state) = api_request(&f, Method::POST, &url, start.clone()).await;
        assert_eq!(status, StatusCode::OK, "{state}");
        assert_eq!(state["output"], "command 中文🙂\n");
        assert_eq!(state["mode"], "command");
    }
    let mut changed = start.clone();
    changed["command"] = json!("different command");
    assert_eq!(
        api_request(&f, Method::POST, &url, changed).await.0,
        StatusCode::CONFLICT
    );
    let mut changed = start.clone();
    changed["directory"] = json!("home");
    assert_eq!(
        api_request(&f, Method::POST, &url, changed).await.0,
        StatusCode::CONFLICT
    );
    let pty = super::url(thread);
    assert_eq!(
        api_request(
            &f,
            Method::POST,
            &pty,
            json!({"action":"open","id":id,"cols":80,"rows":24})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_request(&f, Method::GET, &format!("{pty}&id={id}"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(
        f.service
            .terminals
            .remote
            .revision(
                &crate::terminals::remote::Key {
                    owner: f
                        .service
                        .auth
                        .session_owner(&{
                            let mut h = HeaderMap::new();
                            h.insert("cookie", f.cookie.parse().unwrap());
                            h
                        })
                        .unwrap(),
                    host: "remote:terminal".into(),
                    thread,
                    id
                },
                true
            )
            .await
            .is_none()
    );
    let (_, state) = api_request(&f, Method::GET, &format!("{url}&id={id}"), Value::Null).await;
    let cursor = state["cursor"].as_u64().unwrap();
    let (status, stopped) = api_request(
        &f,
        Method::POST,
        &url,
        json!({"action":"stop","id":id,"after":cursor}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["output"], "stopped\n");
    assert_eq!(stopped["running"], false);
    assert_eq!(
        api_request(&f, Method::POST, &url, start).await.1["running"],
        false
    );
    assert_eq!(factory.commands.load(Ordering::Acquire), 1);
    f.service.terminals.shutdown().await;
}

#[tokio::test]
async fn remote_command_requires_csrf_saved_host_and_login_owned_results() {
    let (mut f, factory) = fixture();
    let url = command_url(Uuid::new_v4());
    let id = Uuid::new_v4();
    let start = json!({"action":"start","id":id,"command":"fixture command"});
    let request = Request::builder()
        .method(Method::POST)
        .uri(&url)
        .header("host", "127.0.0.1:18765")
        .header("cookie", &f.cookie)
        .header("content-type", "application/json")
        .body(Body::from(start.to_string()))
        .unwrap();
    assert_eq!(
        router(f.service.clone())
            .oneshot(request)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(
            &f,
            Method::POST,
            &url.replace("remote%3Aterminal", "remote%3Aunknown"),
            start.clone()
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let mut injected = start.clone();
    injected["cwd"] = json!("/attacker");
    assert_eq!(
        api_request(&f, Method::POST, &url, injected).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(factory.commands.load(Ordering::Acquire), 0);
    assert_eq!(
        api_request(&f, Method::POST, &url, start.clone()).await.0,
        StatusCode::OK
    );
    let read = format!("{url}&id={id}");
    let first = (f.cookie.clone(), f.csrf.clone());
    let (cookie, _) = f
        .service
        .auth
        .create(
            &HeaderMap::new(),
            12,
            "127.0.0.1".parse().unwrap(),
            LoginProof::VerifiedPassword,
        )
        .unwrap();
    f.cookie = cookie.split(';').next().unwrap().into();
    let mut headers = HeaderMap::new();
    headers.insert("cookie", f.cookie.parse().unwrap());
    f.csrf = f.service.auth.session(&headers).unwrap().csrf;
    assert_eq!(
        api_request(&f, Method::GET, &read, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api_request(&f, Method::POST, &url, start).await.0,
        StatusCode::OK
    );
    f.cookie = first.0;
    f.csrf = first.1;
    assert_eq!(
        api_request(&f, Method::POST, "/api/logout", json!({}))
            .await
            .0,
        StatusCode::OK
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while factory.closes.load(Ordering::Acquire) < 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(factory.closes.load(Ordering::Acquire), 1);
    f.service.codex_enabled.store(false, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(5), async {
        while factory.closes.load(Ordering::Acquire) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(factory.commands.load(Ordering::Acquire), 2);
    f.service.terminals.shutdown().await;
}
