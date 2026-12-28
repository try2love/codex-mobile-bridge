use super::transfer_browser::{seed_deepseek, start_deepseek, stop_deepseek};
use super::*;
use bridge_providers::deepseek::Pinned;

const BASE: &str = "/api/desktop-sessions/deepseek";

async fn read(fixture: &ApiFixture, path: &str, id: Uuid) -> Value {
    let url = format!("{BASE}/{path}?sessionId={id}");
    let (status, data) = api_request(fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    data["session"].clone()
}

fn write(session: &Value) -> Value {
    json!({"id":Uuid::new_v4(),"sessionId":session["id"],"expectedState":session["controlRevision"]})
}

async fn post_control(fixture: &ApiFixture, path: &str, body: Value) -> StatusCode {
    api_request(fixture, Method::POST, &format!("{BASE}/{path}"), body)
        .await
        .0
}

async fn upload(fixture: &ApiFixture, url: &str, bytes: &'static [u8]) -> StatusCode {
    let request = Request::builder()
        .method(Method::POST)
        .uri(url)
        .header("host", "127.0.0.1:18765")
        .header("origin", "http://127.0.0.1:18765")
        .header("content-type", "application/octet-stream")
        .header("cookie", &fixture.cookie)
        .header("x-csrf-token", &fixture.csrf)
        .body(Body::from(bytes))
        .unwrap();
    router(fixture.service.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

async fn enable(fixture: &ApiFixture, enabled: bool) {
    let (status, _) = api_request(
        fixture,
        Method::POST,
        "/api/clients",
        json!({"provider":"deepseek","enabled":enabled}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn deepseek_workspace_waits_for_prefetch_and_rechecks_registration() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    enable(&fixture, true).await;
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let instance = Pinned::read(&binding).unwrap().instance_id;
    let id = Uuid::new_v5(&instance, b"session-one").to_string();
    let history = &fixture.service.deepseek;
    for revoke in [false, true] {
        let generation = history.current().unwrap().generation;
        let mut release = Vec::new();
        let mut readers = Vec::new();
        for _ in 0..4 {
            let (tx, rx) = tokio::sync::oneshot::channel::<()>();
            release.push(tx);
            readers.push(history.read(generation, move |_| {
                let _ = rx.blocking_recv();
                Ok(())
            }));
        }
        let readers = futures_util::future::join_all(readers);
        tokio::pin!(readers);
        assert!(futures_util::poll!(&mut readers).is_pending());
        assert!(history.read(generation, |_| Ok(())).await.is_err());
        let workspace = deepseek::workspace_root(&fixture.service, &id, generation);
        tokio::pin!(workspace);
        assert!(futures_util::poll!(&mut workspace).is_pending());
        if revoke {
            enable(&fixture, false).await;
        }
        drop(release);
        if revoke {
            assert_eq!(workspace.await.unwrap_err().status(), StatusCode::FORBIDDEN);
        } else {
            assert_eq!(workspace.await.unwrap(), project.canonicalize().unwrap());
        }
        readers.await;
    }
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_notices_require_native_evidence_and_the_registered_profile() {
    use crate::notifications::{DEEPSEEK_HOST, poll_deepseek};
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let pinned = Pinned::read(&binding).unwrap();
    let id = Uuid::new_v5(&pinned.instance_id, b"session-one");
    let policy = format!("{BASE}/notifications?sessionId={id}");
    let inbox = "/api/mobile/events";
    let events = || api_request(&fixture, Method::GET, inbox, Value::Null);
    let mut scanner = bridge_providers::deepseek::NotificationScanner::default();
    let settings = json!({"requests":"on","completion":"inherit"});
    enable(&fixture, true).await;
    for invalid in [
        format!("{policy}&host=remote"),
        format!("{policy}&entry=other"),
        policy.replace(
            &id.to_string(),
            &Uuid::new_v5(&pinned.instance_id, b"child").to_string(),
        ),
        policy.replace(
            &id.to_string(),
            &Uuid::new_v5(&pinned.instance_id, b"archived").to_string(),
        ),
    ] {
        assert!(
            api_request(&fixture, Method::POST, &invalid, settings.clone())
                .await
                .0
                .is_client_error()
        );
    }
    assert_eq!(
        raw_request(&fixture, Method::POST, &policy, &[], true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, &policy, settings)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &policy, Value::Null)
            .await
            .1["requests"],
        "on"
    );
    poll_deepseek(&fixture.service, &mut scanner).await;
    assert_eq!(events().await.1["cursor"], 0);
    assert!(!root.join("operations.jsonl").exists());
    let initial = read(&fixture, "sync", id).await;
    assert_eq!(
        post_control(&fixture, "resume", write(&initial)).await,
        StatusCode::OK
    );
    let mut send = write(&read(&fixture, "detail", id).await);
    send["mode"] = json!("send");
    send["text"] = json!("complete immediately");
    assert_eq!(post_control(&fixture, "send", send).await, StatusCode::OK);
    poll_deepseek(&fixture.service, &mut scanner).await;
    let (_, first) = events().await;
    assert_eq!(first["cursor"], 1, "{first}");
    assert_eq!(first["events"][0]["kind"], "completion");
    assert_eq!(first["events"][0]["threadId"], id.to_string());
    assert_eq!(first["events"][0]["host"], DEEPSEEK_HOST);
    assert_eq!(first["events"][0]["clientId"], "deepseek");
    let sync = format!("{BASE}/sync?sessionId={id}");
    let (_, page) = api_request(&fixture, Method::GET, &sync, Value::Null).await;
    let seen = &page["notificationRead"];
    assert_eq!(
        seen,
        &json!({"streamId":first["streamId"],"cursor":1,"host":DEEPSEEK_HOST,"threadId":id})
    );
    let mut send = write(&page["session"]);
    send["mode"] = json!("send");
    send["text"] = json!("follow up");
    assert_eq!(post_control(&fixture, "send", send).await, StatusCode::OK);
    poll_deepseek(&fixture.service, &mut scanner).await;
    poll_deepseek(&fixture.service, &mut scanner).await;
    let (_, pending) = events().await;
    assert_eq!(pending["cursor"], 3, "{pending}");
    assert_eq!(pending["unread"]["deepseek"], 3);
    for private in [
        "fixture-tool",
        "private reply",
        "Choose color",
        "session-one",
        &pinned.identity().unwrap(),
    ] {
        assert!(!pending.to_string().contains(private));
    }
    let (status, result) = api_request(
        &fixture,
        Method::POST,
        "/api/mobile/events/read",
        json!({
        "provider":"deepseek", "host":seen["host"], "threadId":id,
        "through":seen["cursor"], "streamId":seen["streamId"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["unread"]["deepseek"], 2);
    let (status, _) = api_request(
        &fixture,
        Method::POST,
        &policy,
        json!({"requests":"off","completion":"on"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, filtered) = events().await;
    assert_eq!(filtered["unread"]["deepseek"], 0);
    assert_eq!(filtered["events"].as_array().unwrap().len(), 1);
    enable(&fixture, false).await;
    let (_, disabled) = events().await;
    assert_eq!(disabled["events"], json!([]));
    assert_eq!(disabled["summary"], json!([]));
    assert_eq!(
        api_request(&fixture, Method::GET, &policy, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_model_requires_a_bound_source_and_native_readback() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let instance = Pinned::read(&binding).unwrap().instance_id;
    let id = Uuid::new_v5(&instance, b"session-one");
    let catalog = format!("{BASE}/catalog?section=models&sessionId={id}");
    enable(&fixture, true).await;
    assert_eq!(
        api_request(&fixture, Method::GET, &catalog, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let detached = read(&fixture, "detail", id).await;
    assert_eq!(
        post_control(&fixture, "resume", write(&detached)).await,
        StatusCode::OK
    );
    let ready = read(&fixture, "sync", id).await;
    let (status, data) = api_request(&fixture, Method::GET, &catalog, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    assert_eq!(data["cache"]["identity"], ready["modelCatalogIdentity"]);
    assert_eq!(data["models"][0]["efforts"], json!(["high"]));
    assert_eq!(ready["capabilities"]["models"], true);
    let mut request = write(&ready);
    request["model"] = json!("deepseek-account/fixture");
    request["modelCatalogIdentity"] = data["cache"]["identity"].clone();
    request["effort"] = json!("high");
    for changes in [
        json!({"modelCatalogIdentity":"stale"}),
        json!({"model":"other/model","manualModel":true}),
        json!({"model":"deepseek-account/unknown"}),
        json!({"effort":"unknown"}),
        json!({"manualEffort":true,"effort":"has spaces"}),
    ] {
        let mut invalid = request.clone();
        invalid
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        assert_eq!(
            post_control(&fixture, "settings", invalid).await,
            StatusCode::CONFLICT
        );
    }
    assert_eq!(
        post_control(&fixture, "settings", request.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "settings", request.clone()).await,
        StatusCode::CONFLICT
    );
    let updated = read(&fixture, "detail", id).await;
    assert_eq!(updated["effort"], "high");
    assert_eq!(
        updated["draftAccountIdentity"],
        ready["draftAccountIdentity"]
    );
    assert_ne!(updated["controlRevision"], ready["controlRevision"]);
    request["id"] = json!(Uuid::new_v4());
    request["expectedState"] = updated["controlRevision"].clone();
    request["model"] = json!("deepseek-account/模型/测试");
    request["manualModel"] = json!(true);
    request["effort"] = json!("extra-high");
    request["manualEffort"] = json!(true);
    assert_eq!(
        post_control(&fixture, "settings", request.clone()).await,
        StatusCode::OK
    );
    let selected = read(&fixture, "sync", id).await;
    assert_eq!(selected["model"], request["model"]);
    assert_eq!(selected["capabilities"]["send"], true);
    request["id"] = json!(Uuid::new_v4());
    request["expectedState"] = selected["controlRevision"].clone();
    request["model"] = json!("deepseek-account/unconfirmed");
    let (status, result) = api_request(
        &fixture,
        Method::POST,
        &format!("{BASE}/settings"),
        request.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(result["status"], "unknown");
    request["id"] = json!(Uuid::new_v4());
    assert_eq!(
        post_control(&fixture, "settings", request).await,
        StatusCode::CONFLICT
    );
    stop_deepseek(host).await.unwrap();
    let log = std::fs::read_to_string(root.join("operations.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 4, "{log}");
}

#[tokio::test]
async fn deepseek_control_requires_explicit_resume_and_fresh_native_authority() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path().to_owned();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(&root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let pinned = Pinned::read(&binding).unwrap();
    let id = Uuid::new_v5(&pinned.instance_id, b"session-one");
    let log = root.join("operations.jsonl");
    enable(&fixture, true).await;
    let initial = read(&fixture, "sync", id).await;
    assert_eq!(initial["readOnly"], true);
    assert_eq!(initial["connectionState"], "detached", "{initial}");
    assert_eq!(initial["capabilities"]["resume"], true);
    let mut resume = write(&initial);
    let image = Uuid::new_v4();
    let png = b"\x89PNG\r\n\x1a\nfixture";
    let url = format!("{BASE}/uploads?sessionId={id}&id={image}&name=test.png");
    let preview = format!("{BASE}/uploads/{image}/preview?sessionId={id}");
    assert_eq!(upload(&fixture, &url, png).await, StatusCode::FORBIDDEN);
    let mut send = resume.clone();
    send["text"] = json!("ready?");
    send["mode"] = json!("send");
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        raw_request(&fixture, Method::POST, &format!("{BASE}/resume"), &[], true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    for name in [b"child".as_slice(), b"archived"] {
        let mut invalid = resume.clone();
        invalid["sessionId"] = json!(Uuid::new_v5(&pinned.instance_id, name));
        assert!(!post_control(&fixture, "resume", invalid).await.is_success());
    }
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        post_control(&fixture, "resume", resume.clone()).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        read(&fixture, "detail", id).await["capabilities"]["resume"],
        false
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    assert!(!log.exists());
    assert_eq!(
        post_control(&fixture, "resume", resume.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "resume", resume.clone()).await,
        StatusCode::CONFLICT
    );
    let ready = read(&fixture, "detail", id).await;
    assert_eq!(ready["capabilities"]["send"], true, "{ready}");
    assert_eq!(ready["capabilities"]["attachments"], true);
    assert_eq!(ready["capabilities"]["projectReferences"], true);
    assert_eq!(
        raw_request(&fixture, Method::POST, &url, &[], true).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        upload(&fixture, &url, b"text").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(upload(&fixture, &url, png).await, StatusCode::OK);
    let (code, headers, bytes) = raw_request(&fixture, Method::GET, &preview, &[], true).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(bytes.as_ref(), png);
    send["id"] = json!(Uuid::new_v4());
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    send["expectedState"] = ready["controlRevision"].clone();
    let mut invalid = send.clone();
    invalid["resolvedFiles"] = json!(["not allowed"]);
    assert!(!post_control(&fixture, "send", invalid).await.is_success());
    let mut invalid = send.clone();
    invalid["resolvedImages"] = json!([{"url":"file:///not-allowed"}]);
    assert!(!post_control(&fixture, "send", invalid).await.is_success());
    send["attachments"] = json!([image, image]);
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::BAD_REQUEST
    );
    send["attachments"] = json!([image]);
    std::fs::write(project.join("my file.txt"), "private contents").unwrap();
    let info = bridge_providers::workspace::info(&project, "my file.txt").unwrap();
    let absolute = info["absolutePath"].as_str().unwrap();
    send["references"] = json!([{"path":"my file.txt","absolutePath":absolute,"scope":"host"}]);
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    send["references"][0]["scope"] = json!("project");
    let (first, second) = tokio::join!(
        post_control(&fixture, "send", send.clone()),
        post_control(&fixture, "send", send.clone())
    );
    assert_ne!(first.is_success(), second.is_success(), "{first} {second}");
    let active = read(&fixture, "sync", id).await;
    let mut scanner = bridge_providers::deepseek::NotificationScanner::default();
    crate::notifications::poll_deepseek(&fixture.service, &mut scanner).await;
    let waiting_approval = fixture.service.deepseek.revision().await.unwrap();
    assert_eq!(active["capabilities"]["send"], false);
    assert_eq!(active["capabilities"]["stop"], true);
    assert_eq!(active["requests"][0]["tool"], "fixture-tool");
    let mut reply = write(&active);
    reply["requestId"] = active["requests"][0]["id"].clone();
    reply["decision"] = json!("always");
    assert_eq!(
        post_control(&fixture, "respond", reply.clone()).await,
        StatusCode::BAD_REQUEST
    );
    reply["decision"] = json!("decline");
    assert_eq!(
        post_control(&fixture, "respond", reply.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "respond", reply).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post_control(&fixture, "stop", write(&active)).await,
        StatusCode::CONFLICT
    );
    let pending = read(&fixture, "detail", id).await;
    assert_eq!(pending["requests"][0]["needsInput"], true);
    let mut answer = write(&pending);
    // An approval resolves in the plugin without changing the history or title.
    assert_ne!(
        fixture.service.deepseek.revision().await.unwrap(),
        waiting_approval
    );
    answer["decision"] = json!("accept");
    answer["requestId"] = pending["requests"][0]["id"].clone();
    answer["answers"] = json!({"color":{"answers":["Red"]}});
    assert_eq!(
        post_control(&fixture, "respond", answer.clone()).await,
        StatusCode::CONFLICT
    );
    answer["answers"]["detail"] = json!({"answers":["because"]});
    answer["answers"]["color"] = json!({"answers":["Red","Blue"]});
    assert_eq!(
        post_control(&fixture, "respond", answer.clone()).await,
        StatusCode::CONFLICT
    );
    answer["answers"]["color"] = json!({"answers":["Red","extra"]});
    assert_eq!(
        post_control(&fixture, "respond", answer.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "respond", answer).await,
        StatusCode::CONFLICT
    );
    let running = read(&fixture, "detail", id).await;
    assert_eq!(running["requests"], json!([]));
    assert_eq!(
        post_control(&fixture, "stop", write(&running)).await,
        StatusCode::OK
    );
    let idle = read(&fixture, "sync", id).await;
    crate::notifications::poll_deepseek(&fixture.service, &mut scanner).await;
    let (_, cancelled) =
        api_request(&fixture, Method::GET, "/api/mobile/events", Value::Null).await;
    assert_eq!(
        cancelled["cursor"], 2,
        "a cancelled turn cannot generate a completion"
    );
    assert_eq!(idle["status"], "idle");
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    send["id"] = json!(Uuid::new_v4());
    send["text"] = json!("unknown delivery");
    send.as_object_mut().unwrap().remove("references");
    send.as_object_mut().unwrap().remove("attachments");
    send["expectedState"] = idle["controlRevision"].clone();
    let (code, result) = api_request(
        &fixture,
        Method::POST,
        &format!("{BASE}/send"),
        send.clone(),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(result["status"], "unknown");
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    send["id"] = json!(Uuid::new_v4());
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    enable(&fixture, false).await;
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::FORBIDDEN
    );
    enable(&fixture, true).await;
    let reenabled = read(&fixture, "detail", id).await;
    assert_eq!(reenabled["readOnly"], true);
    assert_eq!(
        post_control(&fixture, "resume", write(&reenabled)).await,
        StatusCode::OK
    );
    send["expectedState"] = read(&fixture, "sync", id).await["controlRevision"].clone();
    assert_eq!(
        raw_request(&fixture, Method::GET, &preview, &[], true)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post_control(&fixture, "send", send.clone()).await,
        StatusCode::CONFLICT
    );
    stop_deepseek(host).await.unwrap();
    let reloaded = start_deepseek(&root).await.unwrap();
    assert_eq!(
        post_control(&fixture, "send", send).await,
        StatusCode::CONFLICT
    );
    let current = read(&fixture, "detail", id).await;
    assert_eq!(current["readOnly"], true);
    resume["expectedState"] = current["controlRevision"].clone();
    std::fs::rename(&project, root.join("original")).unwrap();
    std::fs::create_dir(&project).unwrap();
    assert_eq!(
        post_control(&fixture, "resume", resume).await,
        StatusCode::CONFLICT
    );
    stop_deepseek(reloaded).await.unwrap();
    let events: Vec<Value> = std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 6, "{events:?}");
    assert_eq!(events[0], "resume");
    assert_eq!(events[1]["sessionId"], "session-one");
    assert_eq!(
        events[1]["content"][0]["text"],
        format!("ready?\n\n@\"{absolute}\"")
    );
    assert_eq!(
        events[1]["content"][1],
        json!({"type":"image", "mediaType":"image/png", "name":"test.png", "data":"iVBORw0KGgpmaXh0dXJl"})
    );
    assert_eq!(events[2], "rejected");
    assert_eq!(
        events[3],
        json!({"answers":[
        {"id":"color","selected":["Red"],"custom":"extra"},
        {"id":"detail","selected":[],"custom":"because"}]})
    );
    assert_eq!(events[4], "stop");
    assert_eq!(events[5]["content"][0]["text"], "unknown delivery");
}
