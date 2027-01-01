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
async fn deepseek_creation_is_bound_to_a_registered_workspace_and_never_replays_unknowns() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let projects = format!("{BASE}/projects");
    let create = format!("{BASE}/create");
    assert_eq!(
        api_request(&fixture, Method::GET, &projects, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    enable(&fixture, true).await;
    let (status, choices) = api_request(&fixture, Method::GET, &projects, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{choices}");
    assert_eq!(choices["browseDirectories"], false);
    assert_eq!(choices["projects"].as_array().unwrap().len(), 1);
    let key = choices["projects"][0]["key"].as_str().unwrap();
    assert_eq!(key.len(), 64);
    let models = format!("{BASE}/create-models?environment=desktop&projectKey={key}");
    let (status, catalog) = api_request(&fixture, Method::GET, &models, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let request = json!({"id":Uuid::new_v4(),"sessionId":null,"environment":"desktop","projectKey":key,
        "model":"deepseek-account/fixture","effort":"high","title":"Selected workspace",
        "modelCatalogIdentity":catalog["cache"]["identity"]});
    let csrf = std::mem::take(&mut fixture.csrf);
    assert_eq!(
        post_control(&fixture, "create", request.clone()).await,
        StatusCode::FORBIDDEN
    );
    fixture.csrf = csrf;
    for (field, value) in [
        ("cwd", json!(project)),
        ("firstMessage", json!("send")),
        ("sessionId", json!("session-one")),
        ("mode", json!("danger-full-access")),
    ] {
        let mut invalid = request.clone();
        invalid[field] = value;
        assert!(
            post_control(&fixture, "create", invalid)
                .await
                .is_client_error()
        );
    }
    for (field, value) in [
        ("model", "other/fixture"),
        ("modelCatalogIdentity", "stale"),
        ("effort", "absent"),
    ] {
        let mut invalid = request.clone();
        invalid[field] = json!(value);
        let (_, blocked) = api_request(&fixture, Method::POST, &create, invalid).await;
        assert_eq!(blocked["status"], "blocked", "{blocked}");
    }
    let log = root.join("operations.jsonl");
    assert!(!log.exists());
    let (status, created) = api_request(&fixture, Method::POST, &create, request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["status"], "ready", "{created}");
    let session = Uuid::parse_str(created["result"]["id"].as_str().unwrap()).unwrap();
    assert_ne!(session.to_string(), request["id"]);
    let row = read(&fixture, "detail", session).await;
    assert_eq!(row["title"], request["title"]);
    assert_eq!(row["effort"], "high");
    assert_eq!(row["connectionState"], "detached");
    let (_, again) = api_request(&fixture, Method::POST, &create, request.clone()).await;
    assert_eq!(again["result"], created["result"]);
    assert_eq!(again["replayed"], true);
    let mut uncertain = request.clone();
    uncertain["title"] = json!("Lost confirmation");
    assert_eq!(
        post_control(&fixture, "create", uncertain.clone()).await,
        StatusCode::CONFLICT
    );
    uncertain["id"] = json!(Uuid::new_v4());
    for replayed in [false, true] {
        let (_, result) = api_request(&fixture, Method::POST, &create, uncertain.clone()).await;
        assert_eq!(result["status"], "unknown");
        assert_eq!(result["replayed"], replayed);
    }
    std::fs::rename(&project, root.join("old-work")).unwrap();
    std::fs::create_dir(&project).unwrap();
    assert_eq!(
        api_request(&fixture, Method::GET, &models, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post_control(&fixture, "create", request).await,
        StatusCode::CONFLICT
    );
    assert_eq!(std::fs::read_to_string(log).unwrap().lines().count(), 2);
    stop_deepseek(host).await.unwrap();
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
async fn deepseek_fork_binds_the_completed_answer_and_does_not_replay_an_unknown_child() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let instance = Pinned::read(&binding).unwrap().instance_id;
    let id = Uuid::new_v5(&instance, b"session-one");
    enable(&fixture, true).await;
    let cold = read(&fixture, "detail", id).await;
    let mut denied = write(&cold);
    denied["messageId"] = json!("1");
    assert_eq!(
        post_control(&fixture, "fork", denied).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post_control(&fixture, "resume", write(&cold)).await,
        StatusCode::OK
    );
    let history = format!("{BASE}/sync?sessionId={id}&turnLimit=3");
    let (_, page) = api_request(&fixture, Method::GET, &history, Value::Null).await;
    assert_eq!(page["session"]["capabilities"]["fork"], true);
    let points: Vec<_> = page["index"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row.get("forkMessageId").is_some())
        .collect();
    assert!(points.len() >= 2);
    assert!(
        points
            .iter()
            .all(|row| row["phase"] == "final_answer" && row["turnStatus"] == "completed")
    );
    let mut input = write(&page["session"]);
    input["messageId"] = points[0]["forkMessageId"].clone();
    let mut wrong = input.clone();
    wrong["messageId"] = json!(format!("0.{}", "a".repeat(64)));
    assert_eq!(
        post_control(&fixture, "fork", wrong).await,
        StatusCode::CONFLICT
    );
    let path = format!("{BASE}/fork");
    let child = Uuid::new_v5(&instance, b"branch-0");
    for replayed in [false, true] {
        let (status, value) = api_request(&fixture, Method::POST, &path, input.clone()).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["result"]["id"], child.to_string(), "{value}");
        assert_eq!(value["replayed"], replayed);
    }
    let fresh = read(&fixture, "detail", child).await;
    assert_eq!(fresh["title"], "Harness branch");
    assert_eq!(fresh["capabilities"]["send"], false);
    assert_eq!(fresh["connectionState"], "detached");
    let mut rename = write(&page["session"]);
    rename["title"] = json!("Lost fork receipt");
    assert_eq!(
        post_control(&fixture, "rename", rename).await,
        StatusCode::OK
    );
    let (_, latest) = api_request(&fixture, Method::GET, &history, Value::Null).await;
    let mut lost = write(&latest["session"]);
    lost["messageId"] = points[1]["forkMessageId"].clone();
    assert_eq!(
        post_control(&fixture, "fork", lost.clone()).await,
        StatusCode::CONFLICT
    );
    lost["messageId"] = latest["index"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row.get("forkMessageId"))
        .nth(1)
        .unwrap()
        .clone();
    for new_id in [false, false, true] {
        if new_id {
            lost["id"] = json!(Uuid::new_v4());
        }
        let (_, receipt) = api_request(&fixture, Method::POST, &path, lost.clone()).await;
        assert_eq!(receipt["status"], "unknown", "{receipt}");
    }
    let log = std::fs::read_to_string(root.join("operations.jsonl")).unwrap();
    assert_eq!(log.lines().filter(|s| s.contains("\"fork\"")).count(), 2);
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_sidebar_checks_the_original_membership_and_revokes_its_writer() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path().to_owned();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(&root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let id = Uuid::new_v5(&Pinned::read(&binding).unwrap().instance_id, b"session-one");
    let endpoint = format!("{BASE}/organization");
    let query = format!("{endpoint}?sessionId={id}");
    enable(&fixture, true).await;
    let (status, panel) = api_request(&fixture, Method::GET, &query, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{panel}");
    assert_eq!(panel["projectReadOnly"], true);
    assert_eq!(panel["sectionScope"], "bridge");
    let section = json!({"id":Uuid::new_v4(),"sessionId":id,"kind":"create-section","title":"Work","expectedState":panel["organizationRevision"]});
    assert_eq!(
        post_control(&fixture, "organization", section).await,
        StatusCode::OK
    );
    assert!(!root.join("operations.jsonl").exists());
    let cold = read(&fixture, "detail", id).await;
    assert_eq!(cold["sectionName"], "Work");
    assert_eq!(
        post_control(&fixture, "resume", write(&cold)).await,
        StatusCode::OK
    );
    let (status, available) = api_request(&fixture, Method::GET, &query, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{available}");
    assert_eq!(available["projectScope"], "native");
    assert_eq!(available["projects"][0]["id"], "native-workspace");
    let attach = json!({"id":Uuid::new_v4(),"sessionId":id,"kind":"project","targetId":"native-workspace",
        "expectedId":null,"expectedState":available["projectRevision"]});
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        post_control(&fixture, "organization", attach.clone()).await,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let mut stale = attach.clone();
    stale["expectedId"] = json!("stale");
    assert_eq!(
        post_control(&fixture, "organization", stale).await,
        StatusCode::CONFLICT
    );
    let (status, result) = api_request(&fixture, Method::POST, &endpoint, attach.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["status"], "confirmed");
    assert_ne!(
        post_control(&fixture, "organization", attach).await,
        StatusCode::OK
    );
    let updated = read(&fixture, "sync", id).await;
    assert_eq!(updated["projectId"], "native-workspace");
    assert_eq!(updated["sectionName"], "Work");
    assert_eq!(updated["capabilities"]["send"], false);
    assert_eq!(
        post_control(&fixture, "resume", write(&updated)).await,
        StatusCode::OK
    );
    let (_, assigned) = api_request(&fixture, Method::GET, &query, Value::Null).await;
    let detach = json!({"id":Uuid::new_v4(),"sessionId":id,"kind":"project","targetId":null,
        "expectedId":"native-workspace","expectedState":assigned["projectRevision"]});
    assert_eq!(
        post_control(&fixture, "organization", detach).await,
        StatusCode::OK
    );
    let unassigned = read(&fixture, "detail", id).await;
    assert!(unassigned["projectId"].is_null());
    assert_eq!(
        post_control(&fixture, "resume", write(&unassigned)).await,
        StatusCode::OK
    );
    let mut rename = write(&read(&fixture, "detail", id).await);
    rename["title"] = json!("Lost membership receipt");
    assert_eq!(
        post_control(&fixture, "rename", rename).await,
        StatusCode::OK
    );
    let (_, latest) = api_request(&fixture, Method::GET, &query, Value::Null).await;
    let lost = json!({"id":Uuid::new_v4(),"sessionId":id,"kind":"project","targetId":"native-workspace",
        "expectedId":null,"expectedState":latest["projectRevision"]});
    let (status, result) = api_request(&fixture, Method::POST, &endpoint, lost.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert_eq!(result["status"], "unknown");
    assert_ne!(
        post_control(&fixture, "organization", lost).await,
        StatusCode::OK
    );
    let log = std::fs::read_to_string(root.join("operations.jsonl")).unwrap();
    let actions: Vec<Value> = log
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(|a| a.get("attach").is_some() || a.get("detach").is_some())
        .collect();
    assert_eq!(
        actions,
        [
            json!({"attach":"session-one"}),
            json!({"detach":"session-one"}),
            json!({"attach":"session-one"})
        ]
    );
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_archive_stops_only_the_bound_target_and_restores_without_a_writer() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path().to_owned();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(&root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let id = Uuid::new_v5(&Pinned::read(&binding).unwrap().instance_id, b"session-one");
    let log = root.join("operations.jsonl");
    let archive = |session: &Value| {
        let mut body = write(session);
        body["archived"] = json!(true);
        body["disconnect"] = json!(true);
        body
    };
    enable(&fixture, true).await;
    let detached = read(&fixture, "detail", id).await;
    assert_eq!(detached["capabilities"]["archive"], false);
    assert_eq!(
        post_control(&fixture, "archive", archive(&detached)).await,
        StatusCode::CONFLICT
    );
    assert!(!log.exists());
    assert_eq!(
        post_control(&fixture, "resume", write(&detached)).await,
        StatusCode::OK
    );
    let ready = read(&fixture, "detail", id).await;
    assert_eq!(ready["capabilities"]["archive"], true);
    let mut unconfirmed = archive(&ready);
    unconfirmed["disconnect"] = json!(false);
    assert_eq!(
        post_control(&fixture, "archive", unconfirmed).await,
        StatusCode::BAD_REQUEST
    );
    let mut send = write(&ready);
    send["text"] = json!("archive while running");
    send["mode"] = json!("send");
    assert_eq!(post_control(&fixture, "send", send).await, StatusCode::OK);
    assert_eq!(
        post_control(&fixture, "archive", archive(&ready)).await,
        StatusCode::CONFLICT
    );
    let busy = read(&fixture, "sync", id).await;
    assert_eq!(busy["status"], "active");
    assert_eq!(busy["capabilities"]["stop"], true);
    assert!(busy.get("openTurnStartSeq").is_none());
    assert_eq!(busy["capabilities"]["archive"], true);
    let path = format!("{BASE}/archive");
    let request = archive(&busy);
    let (status, receipt) = api_request(&fixture, Method::POST, &path, request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["status"], "confirmed");
    assert_eq!(receipt["archived"], true);
    assert_eq!(
        post_control(&fixture, "archive", request).await,
        StatusCode::CONFLICT
    );
    let archived = read(&fixture, "detail", id).await;
    assert_eq!(archived["archived"], true);
    assert_eq!(archived["readOnly"], true);
    assert_eq!(archived["capabilities"]["unarchive"], true);
    for cap in ["archive", "resume", "send", "permissions", "attachments"] {
        assert_eq!(archived["capabilities"][cap], false, "{cap}");
    }
    assert_eq!(
        post_control(&fixture, "resume", write(&archived)).await,
        StatusCode::CONFLICT
    );
    let mut restore = write(&archived);
    restore["archived"] = json!(false);
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        post_control(&fixture, "archive", restore.clone()).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        read(&fixture, "detail", id).await["capabilities"]["unarchive"],
        false
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    assert_eq!(
        post_control(&fixture, "archive", restore.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "archive", restore).await,
        StatusCode::CONFLICT
    );
    let restored = read(&fixture, "sync", id).await;
    assert_eq!(restored["archived"], false);
    assert_eq!(restored["connectionState"], "detached");
    assert_eq!(restored["capabilities"]["send"], false);
    assert_eq!(
        post_control(&fixture, "resume", write(&restored)).await,
        StatusCode::OK
    );
    let mut rename = write(&read(&fixture, "detail", id).await);
    rename["title"] = json!("Lost archive receipt");
    assert_eq!(
        post_control(&fixture, "rename", rename).await,
        StatusCode::OK
    );
    let lost = archive(&read(&fixture, "detail", id).await);
    let (status, receipt) = api_request(&fixture, Method::POST, &path, lost.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(receipt["status"], "unknown");
    assert_eq!(
        post_control(&fixture, "archive", lost).await,
        StatusCode::CONFLICT
    );
    assert_eq!(read(&fixture, "detail", id).await["archived"], true);
    let actions: Vec<Value> = std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        actions[2..6],
        [
            json!({"stopBeforeArchive":"session-one"}),
            json!("stop"),
            json!({"archive":"session-one"}),
            json!({"restore":"session-one"})
        ]
    );
    assert_eq!(
        actions
            .iter()
            .filter(|a| a.get("archive").is_some())
            .count(),
        2
    );
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_maintenance_requires_the_bound_session_and_exact_native_target() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let id = Uuid::new_v5(&Pinned::read(&binding).unwrap().instance_id, b"session-one");
    let tasks = format!("{BASE}/tasks?sessionId={id}");
    enable(&fixture, true).await;
    let detached = read(&fixture, "sync", id).await;
    assert_eq!(detached["contextUsage"]["usedTokens"], 1024);
    assert_eq!(
        api_request(&fixture, Method::GET, &tasks, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post_control(&fixture, "compact", write(&detached)).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post_control(&fixture, "resume", write(&detached)).await,
        StatusCode::OK
    );
    let ready = read(&fixture, "detail", id).await;
    for action in ["compact", "stop-task", "rename", "archive"] {
        assert_eq!(
            raw_request(
                &fixture,
                Method::POST,
                &format!("{BASE}/{action}"),
                &[],
                true
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let mut forbidden = write(&ready);
    forbidden["text"] = json!("/compact");
    assert_eq!(
        post_control(&fixture, "compact", forbidden).await,
        StatusCode::BAD_REQUEST
    );
    let mut rename = write(&ready);
    rename["title"] = json!("new title");
    let (status, confirmed) = api_request(
        &fixture,
        Method::POST,
        &format!("{BASE}/rename"),
        rename.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["status"], "confirmed");
    assert_eq!(
        post_control(&fixture, "rename", rename).await,
        StatusCode::CONFLICT
    );
    let renamed = read(&fixture, "sync", id).await;
    assert_eq!(renamed["title"], "new title");
    assert_eq!(renamed["capabilities"]["compact"], true);
    assert_eq!(
        post_control(&fixture, "compact", write(&ready)).await,
        StatusCode::CONFLICT
    );
    let compact = write(&renamed);
    assert_eq!(
        post_control(&fixture, "compact", compact.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "compact", compact).await,
        StatusCode::CONFLICT
    );
    let after = read(&fixture, "detail", id).await;
    assert_eq!(after["contextUsage"]["usedTokens"], 128);
    let (status, list) = api_request(&fixture, Method::GET, &tasks, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["tasks"].as_array().unwrap().len(), 3);
    assert!(!list.to_string().contains("Other job") && !list.to_string().contains("job:build"));
    let mut stop = write(&after);
    stop["taskId"] = json!(Uuid::new_v4());
    assert_eq!(
        post_control(&fixture, "stop-task", stop.clone()).await,
        StatusCode::CONFLICT
    );
    for index in [0, 2] {
        stop["id"] = json!(Uuid::new_v4());
        stop["taskId"] = list["tasks"][index]["id"].clone();
        assert_eq!(
            post_control(&fixture, "stop-task", stop.clone()).await,
            StatusCode::OK
        );
        assert_eq!(
            post_control(&fixture, "stop-task", stop.clone()).await,
            StatusCode::OK
        );
        stop["id"] = json!(Uuid::new_v4());
        assert_eq!(
            post_control(&fixture, "stop-task", stop.clone()).await,
            StatusCode::CONFLICT
        );
    }
    let (_, list) = api_request(&fixture, Method::GET, &tasks, Value::Null).await;
    assert_eq!(list["tasks"][0]["status"], "killed");
    assert_eq!(list["tasks"][1]["status"], "running");
    assert_eq!(list["tasks"][2]["status"], "idle");
    let log = std::fs::read_to_string(root.join("operations.jsonl")).unwrap();
    let operations: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        json!(operations),
        json!(["resume",{"rename":"new title"},"/compact",{"kill":"build"},{"interrupt":"child-review"}])
    );
    enable(&fixture, false).await;
    assert_eq!(
        api_request(&fixture, Method::GET, &tasks, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_permission_switch_requires_live_catalog_confirmation_and_readback() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let file = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let instance = Pinned::read(&file).unwrap().instance_id;
    let id = Uuid::new_v5(&instance, b"session-one");
    let url = format!("{BASE}/access?sessionId={id}");
    enable(&fixture, true).await;
    let detached = read(&fixture, "detail", id).await;
    assert_eq!(detached["capabilities"]["permissions"], false);
    assert_eq!(
        api_request(&fixture, Method::GET, &url, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post_control(&fixture, "resume", write(&detached)).await,
        StatusCode::OK
    );
    let ready = read(&fixture, "sync", id).await;
    assert_eq!(ready["capabilities"]["permissions"], true);
    assert_eq!(ready["permissionMode"], "workspace-write");
    let (status, catalog) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["options"][2]["requiresConfirmation"], true);
    let mut request = write(&ready);
    request["mode"] = json!("broad");
    request["accessRevision"] = catalog["accessRevision"].clone();
    for changes in [
        json!({}),
        json!({"confirmed":true,"accessRevision":"0".repeat(64)}),
        json!({"confirmed":true,"mode":"custom"}),
    ] {
        let mut invalid = request.clone();
        invalid
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        assert_eq!(
            post_control(&fixture, "access", invalid).await,
            StatusCode::CONFLICT
        );
    }
    request["confirmed"] = json!(true);
    assert_eq!(
        post_control(&fixture, "access", request.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "access", request).await,
        StatusCode::CONFLICT
    );
    let current = read(&fixture, "detail", id).await;
    assert_eq!(current["permissionMode"], "broad");
    assert_eq!(current["capabilities"]["send"], true);
    assert_ne!(
        current["draftAccountIdentity"],
        ready["draftAccountIdentity"]
    );
    let (_, next) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_ne!(next["accessRevision"], catalog["accessRevision"]);
    let mut change = write(&current);
    change["mode"] = json!("unconfirmed");
    change["accessRevision"] = next["accessRevision"].clone();
    let (status, result) = api_request(
        &fixture,
        Method::POST,
        &format!("{BASE}/access"),
        change.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(result["status"], "unknown");
    change["id"] = json!(Uuid::new_v4());
    assert_eq!(
        post_control(&fixture, "access", change).await,
        StatusCode::CONFLICT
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
    // The server must not look up an unbound ID through the native plugin.
    for session in [id, Uuid::new_v5(&instance, b"missing")] {
        let url = format!("{BASE}/catalog?section=models&sessionId={session}");
        assert_eq!(
            api_request(&fixture, Method::GET, &url, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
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
async fn deepseek_prediction_requires_a_live_binding_and_never_posts_a_message() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path().to_owned();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(&root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let id = Uuid::new_v5(&Pinned::read(&binding).unwrap().instance_id, b"session-one");
    let samples = root.join("samples.jsonl");
    let count = || {
        std::fs::read_to_string(&samples)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let url = format!("{BASE}/prediction");
    enable(&fixture, true).await;
    let detached = read(&fixture, "detail", id).await;
    assert!(detached.get("composerPrediction").is_none());
    assert_eq!(
        post_control(&fixture, "resume", write(&detached)).await,
        StatusCode::OK
    );
    let session = read(&fixture, "sync", id).await;
    let hint = &session["composerPrediction"];
    assert_eq!(hint["status"], "available");
    assert_eq!(hint["options"], 1);
    let mut request = json!({"sessionId":id,"generate":true,"predictionId":hint["id"],
        "sourceTurnId":hint["sourceTurnId"],
        "options":{"mode":"native","account":session["draftAccountIdentity"]}});
    assert_eq!(
        raw_request(&fixture, Method::POST, &url, &[], true).await.0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        post_control(&fixture, "prediction", request.clone()).await,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    for extra in [
        json!({"generate":false}),
        json!({"sourceTurnId":"a".repeat(32)}),
        json!({"predictionId":"0".repeat(24)}),
        json!({"input":"injected"}),
        json!({"options":{"mode":"native","account":"other"}}),
    ] {
        let mut bad = request.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(!post_control(&fixture, "prediction", bad).await.is_success());
    }
    assert_eq!(count(), 0);
    let (a, b) = tokio::join!(
        post_control(&fixture, "prediction", request.clone()),
        post_control(&fixture, "prediction", request.clone())
    );
    assert!(a.is_success() || b.is_success());
    let (status, response) = api_request(&fixture, Method::POST, &url, request.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response, json!({"text":"Check the last change"}));
    assert_eq!(count(), 1);
    let mut custom = request.clone();
    custom["options"]["mode"] = json!("custom");
    custom["options"]["effort"] = json!("high");
    for settings in [
        json!({"model":"other/fixture"}),
        json!({"model":"deepseek-account/unlisted"}),
        json!({"effort":"unsupported"}),
        json!({"prompt":"\u{202e}"}),
        json!({"tools":["read"]}),
    ] {
        let mut bad = custom.clone();
        bad["options"]
            .as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        assert!(!post_control(&fixture, "prediction", bad).await.is_success());
    }
    assert_eq!(count(), 1);
    custom["options"]["prompt"] = json!("Unsafe");
    assert_eq!(
        api_request(&fixture, Method::POST, &url, custom.clone()).await,
        (StatusCode::OK, json!({}))
    );
    assert_eq!(count(), 2);
    let live = read(&fixture, "detail", id).await;
    assert_eq!(live["controlRevision"], session["controlRevision"]);
    assert_eq!(live["composerPrediction"], *hint);
    assert!(!live.to_string().contains("Check the last change"));
    request["options"]["mode"] = json!("custom");
    request["options"]["prompt"] = json!("Change the turn");
    assert!(
        !post_control(&fixture, "prediction", request.clone())
            .await
            .is_success()
    );
    assert_eq!(
        post_control(&fixture, "prediction", request).await,
        StatusCode::CONFLICT
    );
    assert_eq!(count(), 3);
    assert_eq!(
        std::fs::read_to_string(root.join("operations.jsonl"))
            .unwrap()
            .trim(),
        "\"resume\""
    );
    stop_deepseek(host).await.unwrap();
}

#[tokio::test]
async fn deepseek_modes_use_the_bound_agent_and_confirm_goal_revisions() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    let host = seed_deepseek(root, &project, true).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let id = Uuid::new_v5(&Pinned::read(&binding).unwrap().instance_id, b"session-one");
    enable(&fixture, true).await;
    let detached = read(&fixture, "detail", id).await;
    assert_eq!(detached["capabilities"]["goal"], false);
    assert_eq!(
        post_control(&fixture, "resume", write(&detached)).await,
        StatusCode::OK
    );
    let ready = read(&fixture, "sync", id).await;
    assert_eq!(ready["capabilities"]["plan"], true);
    assert_eq!(ready["capabilities"]["goal"], true);
    let send = |session: &Value, mode: &str, text: &str| {
        let mut body = write(session);
        body["mode"] = json!("send");
        body["workMode"] = json!(mode);
        body["text"] = json!(text);
        body
    };
    let plan = send(&ready, "plan", "complete immediately");
    for invalid in [
        json!(["review", "review"]),
        json!(["disabled"]),
        json!(["missing"]),
        json!(["installed:@deepseek-ai/dsh-fixture"]),
    ] {
        let mut attempt = plan.clone();
        attempt["plugins"] = invalid;
        assert_eq!(
            post_control(&fixture, "send", attempt).await,
            StatusCode::CONFLICT
        );
    }
    assert_eq!(
        std::fs::read_to_string(root.join("operations.jsonl"))
            .unwrap()
            .trim(),
        r#""resume""#
    );
    assert_eq!(
        post_control(&fixture, "send", plan.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "send", plan).await,
        StatusCode::CONFLICT
    );
    let planned = read(&fixture, "detail", id).await;
    assert_eq!(planned["collaborationMode"], "plan");
    let mut create = send(&planned, "goal", "initial objective");
    create["plugins"] = json!(["review"]);
    assert_eq!(
        post_control(&fixture, "send", create.clone()).await,
        StatusCode::BAD_REQUEST
    );
    create.as_object_mut().unwrap().remove("plugins");
    create["attachments"] = json!([Uuid::new_v4()]);
    assert_eq!(
        post_control(&fixture, "send", create.clone()).await,
        StatusCode::BAD_REQUEST
    );
    create.as_object_mut().unwrap().remove("attachments");
    assert_eq!(
        post_control(&fixture, "send", create.clone()).await,
        StatusCode::OK
    );
    assert_eq!(
        post_control(&fixture, "send", create).await,
        StatusCode::CONFLICT
    );
    let mut current = read(&fixture, "sync", id).await;
    assert_eq!(current["collaborationMode"], "default");
    assert_eq!(current["goal"]["objective"], "initial objective");
    assert_eq!(current["capabilities"]["send"], false);
    assert_eq!(
        raw_request(&fixture, Method::POST, &format!("{BASE}/goal"), &[], true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let original = current["goal"].clone();
    for (op, fields, phase) in [
        ("pause", json!({"status":"paused"}), "paused"),
        ("edit", json!({"objective":"updated objective"}), "paused"),
        ("resume", json!({"status":"active"}), "active"),
        ("clear", json!({}), ""),
    ] {
        let mut action = write(&current);
        action["operation"] = json!(op);
        action["uiLocale"] = json!("zh-CN");
        action["expected"] = current["goal"].clone();
        action
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        if op == "edit" {
            let mut stale = action.clone();
            stale["expected"] = original.clone();
            assert_eq!(
                post_control(&fixture, "goal", stale).await,
                StatusCode::CONFLICT
            );
        }
        assert_eq!(
            post_control(&fixture, "goal", action.clone()).await,
            StatusCode::OK,
            "{op}"
        );
        current = read(&fixture, "detail", id).await;
        if op == "clear" {
            assert!(current["goal"].is_null());
        } else {
            assert_eq!(current["goal"]["status"], phase);
            assert_ne!(current["goal"]["revision"], action["expected"]["revision"]);
        }
    }
    stop_deepseek(host).await.unwrap();
    let log = std::fs::read_to_string(root.join("operations.jsonl")).unwrap();
    let actions: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(actions.len(), 4);
    assert_eq!(actions[0], "resume");
    assert_eq!(actions[1], "/plan");
    assert_eq!(actions[2]["content"][0]["text"], "complete immediately");
    assert_eq!(actions[3], "/plan off");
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
    assert_eq!(ready["capabilities"]["skills"], true);
    let (status, catalog) = api_request(
        &fixture,
        Method::GET,
        &format!("{BASE}/catalog?sessionId={id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["nativeSkillCommands"], true);
    assert_eq!(catalog["skills"][0]["id"], "review");
    assert_eq!(catalog["skills"][2]["selectable"], false);
    assert_eq!(catalog["skills"][3]["selectable"], false);
    assert_eq!(catalog["skills"][4]["kind"], "plugin");
    assert_eq!(catalog["skills"][4]["selectable"], false);
    assert!(!catalog.to_string().contains("private-provider"));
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
    send["plugins"] = json!(["review", "test-api"]);
    let (first, second) = tokio::join!(
        post_control(&fixture, "send", send.clone()),
        post_control(&fixture, "send", send.clone())
    );
    assert_ne!(first.is_success(), second.is_success(), "{first} {second}");
    let active = read(&fixture, "sync", id).await;
    let mut scanner = bridge_providers::deepseek::NotificationScanner::default();
    crate::notifications::poll_deepseek(&fixture.service, &mut scanner).await;
    let generation = fixture.service.deepseek.current().unwrap().generation;
    let revisions = || {
        fixture
            .service
            .deepseek
            .revisions(generation, [id.to_string()].into())
    };
    let (waiting_list, waiting_sessions) = revisions().await.unwrap();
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
    let (updated_list, updated_sessions) = revisions().await.unwrap();
    assert_ne!(updated_list, waiting_list);
    assert_ne!(
        updated_sessions[&id.to_string()],
        waiting_sessions[&id.to_string()]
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
    send.as_object_mut().unwrap().remove("plugins");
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
        format!("/review /test-api\n\nready?\n\n@\"{absolute}\"")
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
