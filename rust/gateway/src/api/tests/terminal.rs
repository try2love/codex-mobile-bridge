use super::*;

#[tokio::test]
async fn linux_pty_keeps_its_process_and_input_receipts_until_close() {
    // Test through the real route, in a separate process so login startup and
    // history are isolated without changing the test runner's environment.
    const CHILD: &str = "CMB_TEST_LINUX_WORKBENCH_PTY";
    if std::env::var_os(CHILD).is_none() {
        let directory = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "api::tests::terminal::linux_pty_keeps_its_process_and_input_receipts_until_close",
                "--nocapture",
            ])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", directory.path())
            .env("HISTFILE", "/dev/null")
            .env(CHILD, directory.path())
            .current_dir(directory.path())
            .status()
            .unwrap();
        assert!(status.success() && directory.path().join("checked").exists());
        return;
    }
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let project = fixture._temp.path().join("working");
    let db = rusqlite::Connection::open(
        fixture
            .service
            .profile
            .codex_home
            .join("state_fixture.sqlite"),
    )
    .unwrap();
    db.execute("UPDATE threads SET cwd=?1", [project.to_str().unwrap()])
        .unwrap();
    drop(db);
    let url = format!("/api/sessions/{thread}/terminal?host=local&mode=pty");
    let id = Uuid::new_v4();
    let read = format!("{url}&id={id}&after=0&waitMs=0");
    let (status, unavailable) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{unavailable}");
    assert_eq!(unavailable["code"], "terminal_project_unavailable");
    let (status, home) = api_request(
        &fixture,
        Method::GET,
        &format!("{url}&directory=home"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert_eq!(
        home["cwd"],
        json!(
            bridge_platform::terminal::login()
                .unwrap()
                .home
                .canonicalize()
                .unwrap()
        )
    );
    std::fs::create_dir(&project).unwrap();
    let open = json!({"action":"open","id":id,"cols":92,"rows":31});
    let (status, info) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["mode"], "pty");
    assert_eq!(info["cwd"], json!(project));
    assert_eq!(
        api_request(&fixture, Method::GET, &read, Value::Null)
            .await
            .1["code"],
        "terminal_missing"
    );
    let mut invalid = open.clone();
    invalid["cwd"] = json!("/");
    assert!(
        api_request(&fixture, Method::POST, &url, invalid)
            .await
            .0
            .is_client_error()
    );
    assert!(
        api_request(
            &fixture,
            Method::POST,
            &url.replace("host=local", "host=ssh"),
            open.clone()
        )
        .await
        .0
        .is_client_error()
    );
    let correct_csrf = std::mem::replace(&mut fixture.csrf, "wrong".into());
    assert_eq!(
        api_request(&fixture, Method::POST, &url, open.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    fixture.csrf = correct_csrf;
    let (status, opened) = api_request(&fixture, Method::POST, &url, open.clone()).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_eq!(opened["running"], true);
    let (cookie, _) = fixture
        .service
        .auth
        .create(
            &HeaderMap::new(),
            12,
            "127.0.0.1".parse().unwrap(),
            LoginProof::VerifiedPassword,
        )
        .unwrap();
    let owner = std::mem::replace(
        &mut fixture.cookie,
        cookie.split(';').next().unwrap().into(),
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &read, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    fixture.cookie = owner;
    let resize = json!({"action":"resize","id":id,"cols":81,"rows":23});
    assert_eq!(
        api_request(&fixture, Method::POST, &url, resize).await.1["resized"],
        true
    );
    let mut input = json!({"action":"input","id":id,"inputId":Uuid::new_v4(),"data":"printf x >> count; stty size > dimensions; export PTY_VALUE=kept\r"});
    for _ in 0..2 {
        let (status, accepted) = api_request(&fixture, Method::POST, &url, input.clone()).await;
        assert_eq!(status, StatusCode::OK, "{accepted}");
        assert_eq!(accepted["accepted"], true);
    }
    input["data"] = json!("printf 'PTY-%s' \"$PTY_VALUE\" > reply\r");
    assert_eq!(
        api_request(&fixture, Method::POST, &url, input.clone())
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    input["inputId"] = json!(Uuid::new_v4());
    assert_eq!(
        api_request(&fixture, Method::POST, &url, input).await.0,
        StatusCode::OK
    );
    for _ in 0..100 {
        if std::fs::read(project.join("reply")).is_ok_and(|bytes| bytes == b"PTY-kept") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(std::fs::read(project.join("reply")).unwrap(), b"PTY-kept");
    assert_eq!(std::fs::read(project.join("count")).unwrap(), b"x");
    assert_eq!(
        std::fs::read_to_string(project.join("dimensions"))
            .unwrap()
            .trim(),
        "23 81"
    );
    let complete = json!({"action":"complete","id":id,"text":"cat rep","selectionStart":7});
    let (status, result) = api_request(&fixture, Method::POST, &url, complete).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["candidates"][0]["insertText"], "reply");
    std::fs::rename(&project, fixture._temp.path().join("moved")).unwrap();
    let mut reopen = open.clone();
    reopen["directory"] = json!("home");
    let (status, existing) = api_request(&fixture, Method::POST, &url, reopen).await;
    assert_eq!(status, StatusCode::OK, "{existing}");
    assert_eq!(existing["cwd"], json!(project));
    assert_eq!(existing["running"], true);
    assert!(existing["cursor"].as_u64().unwrap() > 0);
    assert_eq!(
        api_request(
            &fixture,
            Method::POST,
            &url,
            json!({"action":"close","id":id})
        )
        .await
        .1["closed"],
        true
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &read, Value::Null)
            .await
            .1["running"],
        false
    );
    assert_eq!(
        api_request(&fixture, Method::POST, &url, open).await.1["running"],
        false
    );
    std::fs::write("checked", []).unwrap();
}
