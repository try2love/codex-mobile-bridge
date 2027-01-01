use anyhow::Result;
use bridge_gateway::{Pairing, RunningGateway};
use bridge_storage::{Directory, Profile};
use reqwest::{Client, StatusCode};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use uuid::Uuid;

fn fixture(home: &Path) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let sessions = home.join("sessions");
    fs::create_dir_all(&sessions)?;
    let file = sessions.join("fixture.jsonl");
    let records = [
        json!({"type":"session_meta","payload":{"id":id}}),
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-a"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"第一条"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"第二条"}]}}),
    ];
    fs::write(
        &file,
        records
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )?;
    let db = Connection::open(home.join("state_5.sqlite"))?;
    db.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,model_provider TEXT,archived INTEGER,source TEXT,originator TEXT,rollout_path TEXT);")?;
    db.execute("INSERT INTO threads VALUES(?1,'示例会话','/fixture',12,'fixture',0,'vscode','Codex Desktop',?2)",params![id.to_string(),file.to_str()])?;
    Ok(id)
}

#[tokio::test]
async fn embedded_gateway_preserves_web_contract_and_releases_resources() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("fixture-home");
    let id = fixture(&home)?;
    let dir = Directory::open(temp.path().join("profile"))?;
    let password = bridge_storage::secret();
    dir.save(&Profile::new(home, 0, &password)?)?;
    let gateway = RunningGateway::start(&dir).await?;
    let state = gateway.status();
    assert_eq!(state["pid"], std::process::id());
    assert!(!dir.root().join("control.json").exists());
    assert!(RunningGateway::start(&dir).await.is_err());
    let origin = state["url"].as_str().unwrap();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()?;
    let get = |path: &str| client.get(format!("{origin}{path}"));
    let post = |path: &str| {
        client
            .post(format!("{origin}{path}"))
            .header("origin", origin)
    };
    assert!(get("/").send().await?.text().await?.contains("login-form"));
    assert_eq!(
        get("/app.js")
            .send()
            .await?
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-cache")
    );
    let app_response = get("/app.js").send().await?;
    let app_etag = app_response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_owned();
    let app_digest = app_etag
        .strip_prefix("\"sha256-")
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap();
    let immutable_response = get(&format!("/app.js?v={app_digest}")).send().await?;
    assert_eq!(
        immutable_response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("public, max-age=31536000, immutable")
    );
    let not_modified = get(&format!("/app.js?v={app_digest}"))
        .header("if-none-match", &app_etag)
        .send()
        .await?;
    assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
    assert!(not_modified.headers().get("content-length").is_none());
    assert!(
        get("/app.js")
            .send()
            .await?
            .text()
            .await?
            .contains("/api/auth")
    );
    assert_eq!(
        get("/control.json").send().await?.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get("/api/sessions").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&format!("/api/sessions/{id}/observe"))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(&format!("/api/sessions/{id}/send"))
            .json(&json!({"id":Uuid::new_v4(),"text":"hello"}))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(&format!("/api/sessions/{id}/stop"))
            .json(&json!({"expectedTurnId":"turn-a"}))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get("/api/auth")
            .header("host", "foreign.invalid")
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{origin}/api/login"))
            .json(&json!({}))
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    let login = post("/api/login")
        .json(&json!({"username":"admin","password":password}))
        .send()
        .await?
        .error_for_status()?;
    let cookie = login.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = login.json::<Value>().await?["csrf"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = |path: &str| get(path).header("cookie", &cookie);
    let write = |path: &str| {
        post(path)
            .header("cookie", &cookie)
            .header("x-csrf-token", &csrf)
    };
    assert_eq!(
        write(&format!("/api/sessions/{id}/respond"))
            .json(&json!({"requestId":7,"response":{"decision":"accept"}}))
            .send()
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/respond"))
            .json(&json!({"requestId":7,"response":{"decision":"accept"},"threadId":"spoofed"}))
            .send()
            .await?
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/respond?host=other"))
            .json(&json!({"requestId":7,"response":{"decision":"accept"}}))
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post("/api/logout")
            .header("cookie", &cookie)
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(!write("/api/stop").send().await?.status().is_success());
    assert_eq!(
        read("/api/sessions?host=other").send().await?.status(),
        StatusCode::BAD_REQUEST
    );
    let list = read("/api/sessions?scope=host&host=local")
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(list["sessions"][0]["id"], id.to_string());
    assert_eq!(list["sessions"][0]["access"]["canSend"], false);
    let observation = read(&format!("/api/sessions/{id}/observe"))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(observation["loaded"], false);
    assert_eq!(observation["reason"], "runtimeNotRunning");
    assert_eq!(
        write(&format!("/api/sessions/{id}/send"))
            .json(&json!({"id":Uuid::new_v4(),"text":"hello","mode":"send",
                "skills":[],"workMode":"default","attachments":[],"uiLocale":"zh-CN"}))
            .send()
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/send"))
            .json(&json!({"id":Uuid::new_v4(),"text":"hello","owner":{"runtime":"spoofed"}}))
            .send()
            .await?
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/stop"))
            .json(&json!({}))
            .send()
            .await?
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/stop"))
            .json(&json!({"expectedTurnId":"turn-a","turnId":"turn-b"}))
            .send()
            .await?
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/stop"))
            .json(&json!({"expectedTurnId":"turn-a"}))
            .send()
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/send?host=other"))
            .json(&json!({"id":Uuid::new_v4(),"text":"hello"}))
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        write(&format!("/api/sessions/{id}/reconnect"))
            .json(&json!({"activate":false}))
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    let page = read(&format!("/api/sessions/{id}/timeline?limit=1"))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(page["rows"][0]["text"], "第二条");
    assert_eq!(page["hasMore"], true);
    let older = read(&format!(
        "/api/sessions/{id}/timeline?before={}",
        page["before"].as_str().unwrap()
    ))
    .send()
    .await?
    .json::<Value>()
    .await?;
    assert_eq!(older["rows"][0]["text"], "第一条");
    assert!(
        gateway
            .pairing(Pairing::Create { url: origin.into() })
            .is_err()
    );
    assert_eq!(
        post("/api/pair")
            .json(&json!({"token":"invalid"}))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(write("/api/logout").send().await?.status(), StatusCode::OK);
    assert_eq!(
        read("/api/sessions").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    gateway.stop().await?;
    assert!(dir.lock().is_ok());
    let address = origin.strip_prefix("http://").unwrap();
    assert!(tokio::net::TcpListener::bind(address).await.is_ok());
    assert!(!dir.root().join("control.json").exists());
    Ok(())
}

#[tokio::test]
async fn display_preferences_publish_only_committed_revisions_and_survive_restart() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let directory = Directory::open(temp.path().join("profile"))?;
    let path = directory.root().join("display-preferences.json");
    let password = bridge_storage::secret();
    directory.save(&Profile::new(temp.path().join("codex"), 0, &password)?)?;
    fs::write(&path, b"invalid")?;
    assert!(RunningGateway::start(&directory).await.is_err());
    fs::write(
        &path,
        br#"{"revision":4,"values":{"composer-preferences":{}}}"#,
    )?;
    let gateway = RunningGateway::start(&directory).await?;
    let state = gateway.status();
    let origin = state["url"].as_str().unwrap();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()?;
    let endpoint = format!("{origin}/api/display-preferences");
    let auth_url = format!("{origin}/api/auth");
    let public = client.get(&auth_url).send().await?.json::<Value>().await?;
    assert!(public.get("displayPreferences").is_none());
    assert_eq!(
        client.get(&endpoint).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    let login = client
        .post(format!("{origin}/api/login"))
        .header("origin", origin)
        .json(&json!({"username":"admin","password":password}))
        .send()
        .await?
        .error_for_status()?;
    let cookie = login.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let auth = client
        .get(&auth_url)
        .header("cookie", &cookie)
        .send()
        .await?
        .json::<Value>()
        .await?;
    let id = &auth["displayPreferences"]["gatewayId"];
    assert_eq!(id.as_str().unwrap().len(), 32);
    assert_eq!(
        auth["displayPreferences"],
        json!({"gatewayId":id,"version":1,"sync":true,"sessionLists":true})
    );
    assert!(
        auth["updateTopics"]
            .as_array()
            .unwrap()
            .contains(&json!("display-preferences"))
    );
    let post = |url: &str| {
        client
            .post(url)
            .header("cookie", &cookie)
            .header("origin", origin)
    };
    let write = |url: &str| post(url).header("x-csrf-token", auth["csrf"].as_str().unwrap());
    let import = |size| json!({"key":"appearance","ifAbsent":true,"value":{"fontSize":size}});
    assert_eq!(
        post(&endpoint).json(&import(12)).send().await?.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        write(&format!("{endpoint}?key=appearance"))
            .json(&import(12))
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    for bad in [
        json!({"key":"other","value":{}}),
        json!({"key":"list-source:claude","value":{"value":"desktop"}}),
        json!({"key":"list-mode:codex","value":{"value":"project","query":"private"}}),
        json!({"key":"appearance","value":[]}),
        json!({"key":"appearance","value":{},"ifAbsent":1}),
        json!({"key":"appearance","value":{},"extra":false}),
    ] {
        assert_eq!(
            write(&endpoint).json(&bad).send().await?.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let updates = format!("{origin}/api/updates");
    let invalid = json!({"specs":[{"kind":"display-preferences","id":"anything"}]});
    assert!(
        write(&updates)
            .json(&invalid)
            .send()
            .await?
            .status()
            .is_client_error()
    );
    let specs = json!({"specs":[{"kind":"clients"},{"kind":"display-preferences"}]});
    let mut stream = write(&updates)
        .json(&specs)
        .send()
        .await?
        .error_for_status()?;
    assert_eq!(next_update(&mut stream).await?["changed"], json!([0, 1]));
    let (first, second) = tokio::try_join!(
        write(&endpoint).json(&import(16)).send(),
        write(&endpoint).json(&import(20)).send()
    )?;
    let first = first.error_for_status()?.json::<Value>().await?;
    assert_eq!(first, second.error_for_status()?.json::<Value>().await?);
    assert_eq!(first["revision"], 5);
    assert_eq!(first["gatewayId"], *id);
    assert_eq!(first["values"]["composer-preferences"], json!({}));
    assert!(matches!(
        first["values"]["appearance"]["fontSize"].as_u64(),
        Some(16 | 20)
    ));
    assert_eq!(
        next_update(&mut stream).await?,
        json!({"changed":[1],"unavailable":[]})
    );
    let noop = json!({"key":"composer-preferences","ifAbsent":true,"value":{"style":"both"}});
    assert_eq!(
        write(&endpoint)
            .json(&noop)
            .send()
            .await?
            .json::<Value>()
            .await?,
        first
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), stream.chunk())
            .await
            .is_err()
    );
    let choice = json!({"key":"list-source:antigravity","value":{"value":"app"}});
    let saved = write(&endpoint)
        .json(&choice)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(saved["revision"], 6);
    assert_eq!(saved["values"]["list-source:antigravity"], choice["value"]);
    assert_eq!(saved["values"]["appearance"], first["values"]["appearance"]);
    assert_eq!(next_update(&mut stream).await?["changed"], json!([1]));
    drop(stream);
    gateway.stop().await?;
    let reopened = RunningGateway::start(&directory).await?;
    let next = reopened.status();
    assert_ne!(next["instanceId"], state["instanceId"]);
    let result = client
        .get(format!(
            "{}/api/display-preferences",
            next["url"].as_str().unwrap()
        ))
        .header("cookie", &cookie)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(result, saved);
    reopened.stop().await
}

async fn next_update(stream: &mut reqwest::Response) -> Result<Value> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\n\n") {
        let Some(chunk) = tokio::time::timeout(Duration::from_secs(4), stream.chunk()).await??
        else {
            anyhow::bail!("subscription closed before delivering an event");
        };
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"data:").unwrap(),
    )?)
}

#[tokio::test]
async fn shutdown_cancels_live_subscriptions_before_restart() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("fixture-home");
    let id = fixture(&home)?;
    let dir = Directory::open(temp.path().join("profile"))?;
    let password = bridge_storage::secret();
    let mut profile = Profile::new(home, 0, &password)?;
    dir.save(&profile)?;
    let gateway = RunningGateway::start(&dir).await?;
    let first = gateway.instance();
    let status = gateway.status();
    let origin = status["url"].as_str().unwrap();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(25))
        .build()?;
    let login = client
        .post(format!("{origin}/api/login"))
        .header("origin", origin)
        .json(&json!({"username":"admin","password":password}))
        .send()
        .await?
        .error_for_status()?;
    let cookie = login.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = login.json::<Value>().await?["csrf"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut subscription = client
        .post(format!("{origin}/api/updates"))
        .header("origin", origin)
        .header("cookie", &cookie)
        .header("x-csrf-token", csrf)
        .json(&json!({"specs":[{"kind":"clients"}]}))
        .send()
        .await?
        .error_for_status()?;
    let mut events = client
        .get(format!("{origin}/api/sessions/{id}/events"))
        .header("cookie", &cookie)
        .send()
        .await?
        .error_for_status()?;
    assert!(subscription.chunk().await?.is_some());
    assert!(events.chunk().await?.is_some());
    tokio::time::timeout(Duration::from_secs(5), gateway.stop()).await??;
    for stream in [&mut events, &mut subscription] {
        tokio::time::timeout(Duration::from_secs(2), async {
            while stream.chunk().await?.is_some() {}
            Ok::<_, reqwest::Error>(())
        })
        .await??;
    }
    profile.port = origin.rsplit_once(':').unwrap().1.parse()?;
    dir.save(&profile)?;
    let next = RunningGateway::start(&dir).await?;
    assert_ne!(first, next.instance());
    assert_eq!(
        client
            .get(format!("{origin}/api/sessions"))
            .header("cookie", cookie)
            .send()
            .await?
            .status(),
        StatusCode::OK
    );
    next.stop().await
}
