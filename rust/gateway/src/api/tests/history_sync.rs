use super::*;

mod recorded_files;

#[tokio::test]
async fn body_windows_verify_unicode_prefixes_and_reject_stale_or_ambiguous_ranges() {
    let fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let text = "😀界".repeat(18_000);
    append(
        &fixture,
        thread,
        [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"window"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"text","text":"Read a long reply"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"text","text":text}]}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"window"}}),
        ],
    );
    let page = sync(&fixture, thread, "turnLimit=1").await;
    let row = page["rows"].as_array().unwrap().last().unwrap();
    assert_eq!(row["bodyChars"], 36_000);
    assert_eq!(
        row["bodyHash"],
        hex::encode(&Sha256::digest(text.as_bytes())[..12])
    );
    let key = row["key"].as_str().unwrap();
    let version = row["version"].as_str().unwrap();
    let preview = row["text"].as_str().unwrap();
    let preview_chars = preview.chars().count();
    let preview_hash = hex::encode(&Sha256::digest(preview.as_bytes())[..12]);
    let old = "0".repeat(24);
    let hint = format!(
        "turnLimit=1&known={key}:{old}&prefix={key}:{preview_chars}:{preview_hash}:36000:{}",
        row["bodyHash"].as_str().unwrap()
    );
    let hinted = sync(&fixture, thread, &hint).await;
    let restored = hinted["rows"].as_array().unwrap().last().unwrap();
    assert_eq!(hinted["bodySync"], 1);
    assert_eq!(restored["textOffset"], preview_chars);
    assert_eq!(restored["text"], "");
    assert_eq!(restored["bodyBase"], old);
    let rejected = sync(
        &fixture,
        thread,
        &hint.replace(&preview_hash, &"0".repeat(24)),
    )
    .await;
    let unchanged = rejected["rows"].as_array().unwrap().last().unwrap();
    assert_eq!(unchanged["text"], preview);
    assert!(unchanged.get("textOffset").is_none());
    let request = format!("mode=body&key={key}&version={version}&blocks=2");
    let prefix: String = text.chars().take(6000).collect();
    let hash = hex::encode(&Sha256::digest(prefix.as_bytes())[..12]);
    let body = sync(&fixture, thread, &format!("{request}&reuse=0:6000:{hash}")).await;
    assert_eq!(body["kept"], json!([6000, 0]));
    assert_eq!(body["reusedBytes"], prefix.len());
    assert_eq!(body["next"], 32_000);
    assert_eq!(
        body["text"],
        text.chars().skip(6000).take(26_000).collect::<String>()
    );
    let tail = sync(
        &fixture,
        thread,
        &format!("mode=body&key={key}&version={version}&blocks=1&offset=32000"),
    )
    .await;
    assert_eq!(tail["text"], text.chars().skip(32_000).collect::<String>());
    assert_eq!(tail["next"], Value::Null);
    let full = sync(
        &fixture,
        thread,
        &format!("{request}&reuse=0:6000:{}", "0".repeat(24)),
    )
    .await;
    assert!(full.get("kept").is_none());
    assert_eq!(full["text"], text.chars().take(32_000).collect::<String>());
    for suffix in [
        "&blocks=17".to_owned(),
        "&offset=1".to_owned(),
        "&fileIndex=0".to_owned(),
        format!("&ifVersion={version}"),
        format!("&reuse=0:6000:{hash}&reuse=0:6000:{hash}"),
        format!("&reuse=2:1:{hash}"),
        format!("&reuse=0:16001:{hash}"),
    ] {
        let path = format!("/api/sessions/{thread}/sync?host=local&{request}{suffix}");
        assert_eq!(
            api_request(&fixture, Method::GET, &path, Value::Null)
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{suffix}"
        );
    }
    let stale = format!(
        "/api/sessions/{thread}/sync?host=local&mode=body&key={key}&version={}&blocks=2",
        "0".repeat(24)
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &stale, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(fixture.service.live_sessions.read().await.is_empty());
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

async fn sync(fixture: &ApiFixture, thread: Uuid, query: &str) -> Value {
    let path = format!("/api/sessions/{thread}/sync?host=local&{query}");
    let (status, value) = api_request(fixture, Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    value
}

#[tokio::test]
async fn conversation_cache_range_body_and_watch_share_the_passive_snapshot() {
    let fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let page = sync(&fixture, thread, "mode=recent&turnLimit=1").await;
    assert_eq!(page["rows"].as_array().unwrap().len(), 2);
    assert_eq!(page["rows"][0]["text"], "question-4");
    assert_eq!(page["rows"][0]["originalQuestion"], true);
    assert_eq!(page["rows"][1]["truncated"], true);
    assert_eq!(page["meta"]["access"]["gateway"], "rust");
    assert_eq!(page["meta"]["access"]["canSend"], false);
    assert_eq!(
        page["meta"]["notificationRead"]["threadId"],
        thread.to_string()
    );
    let before = page["before"].as_str().unwrap();
    let key = page["rows"][1]["key"].as_str().unwrap();
    let version = page["rows"][1]["version"].as_str().unwrap();
    assert_eq!(key.len(), 26);
    assert_eq!(page["rows"][1]["detailCursor"], key);
    assert_eq!(page["rows"][1]["id"], key);
    assert_eq!(version.len(), 24);
    let known = sync(
        &fixture,
        thread,
        &format!("turnLimit=1&known={key}%3A{version}"),
    )
    .await;
    assert_eq!(known["index"], page["index"]);
    assert_eq!(known["version"], page["version"]);
    assert_eq!(known["unchanged"], json!([key]));
    assert_eq!(known["rows"].as_array().unwrap().len(), 1);
    assert_eq!(known["reusedBytes"], 6000);
    let cached = sync(
        &fixture,
        thread,
        &format!(
            "turnLimit=1&ifVersion={}",
            page["version"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(cached["notModified"], true);
    assert_eq!(cached["rows"], json!([]));
    assert_eq!(cached["before"], before);
    assert!(cached["meta"]["notificationRead"].is_object());
    let probe = sync(&fixture, thread, "turnLimit=1&indexOnly=1").await;
    assert_eq!(probe["index"], page["index"]);
    assert_eq!(probe["rows"], json!([]));
    let held = hex::encode(&Sha256::digest(b"question-4")[..12]);
    let reused = sync(&fixture, thread, &format!("turnLimit=1&heldText={held}")).await;
    assert_eq!(reused["rows"][0]["textRef"], held);
    assert!(reused["rows"][0].get("text").is_none());
    let omitted = sync(&fixture, thread, "turnLimit=1&omitTurn=turn-4").await;
    assert_eq!(omitted["index"], json!([]));
    assert_eq!(omitted["before"], before);
    let older = sync(
        &fixture,
        thread,
        &format!("mode=older&before={before}&limit=2"),
    )
    .await;
    assert_eq!(older["rows"][0]["text"], "question-3");
    let range = sync(
        &fixture,
        thread,
        &format!("mode=range&start={before}&end={key}"),
    )
    .await;
    assert_eq!(range["range"]["complete"], true);
    assert_eq!(range["index"], page["index"]);
    let body = sync(
        &fixture,
        thread,
        &format!("mode=body&key={key}&version={version}&offset=6000"),
    )
    .await;
    assert_eq!(body["text"], "x".repeat(1008));
    assert_eq!(body["next"], Value::Null);
    let watch = sync(
        &fixture,
        thread,
        &format!(
            "mode=watch&ifVersion={}&waitMs=1",
            page["sourceVersion"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(watch["notModified"], true);
    assert!(fixture.service.live_sessions.read().await.is_empty());
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

fn append(fixture: &ApiFixture, thread: Uuid, events: impl IntoIterator<Item = Value>) {
    use std::io::Write;
    let path = fixture
        .service
        .profile
        .codex_home
        .join("sessions")
        .join(format!("{thread}.jsonl"));
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    for event in events {
        writeln!(file, "{event}").unwrap();
    }
}

#[tokio::test]
async fn process_rows_only_expose_authorized_history_and_keep_native_boundaries() {
    let fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let image = Uuid::new_v4();
    fixture
        .service
        .uploads
        .put(
            thread,
            image,
            "fixture.png",
            &[137, 80, 78, 71, 13, 10, 26, 10, 1, 2],
        )
        .unwrap();
    let images = fixture
        .service
        .uploads
        .resolve(thread, &[image.to_string()])
        .unwrap();
    append(
        &fixture,
        thread,
        [
            json!({"type":"event_msg","timestamp":"2026-12-22T10:00:00Z","payload":{"type":"task_started","turn_id":"work"}}),
            json!({"type":"turn_context","payload":{"turn_id":"work","model":"native-model","effort":"high"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"question"},{"type":"localImage","path":images[0].path},{"type":"image","path":"private-unregistered.png"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":"working"}}),
            json!({"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"safe summary"}],"content":"private-reasoning"}}),
            json!({"type":"response_item","payload":{"type":"commandExecution","command":"test","aggregatedOutput":"中".repeat(7000),"status":"completed"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":"ready"}}),
            json!({"type":"event_msg","timestamp":"2026-12-22T10:00:06Z","payload":{"type":"task_complete","turn_id":"work"}}),
        ],
    );
    let page = sync(&fixture, thread, "turnLimit=1").await;
    assert_eq!(page["rows"].as_array().unwrap().len(), 3);
    assert_eq!(page["rows"][0]["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(
        page["rows"][0]["attachments"][0]["uploadId"],
        image.to_string()
    );
    assert!(page["rows"][0]["attachments"][0].get("path").is_none());
    assert!(!page.to_string().contains("private-"));
    assert!(!page.to_string().contains("working"));
    assert_eq!(page["rows"][2]["phase"], "final_answer");
    assert_eq!(page["rows"][2]["model"], "native-model");
    assert_eq!(page["rows"][2]["effort"], "high");
    assert_eq!(page["turns"][0]["status"], "completed");
    assert_eq!(page["turns"][0]["startedAt"], "2026-12-22T10:00:00Z");
    assert_eq!(page["turns"][0]["completedAt"], "2026-12-22T10:00:06Z");
    let group = page["rows"][1]["processCursor"].as_str().unwrap();
    assert_eq!(page["turns"][0]["processes"][0]["key"], group);
    let steps = sync(
        &fixture,
        thread,
        &format!("mode=process&key={group}&limit=2"),
    )
    .await;
    assert_eq!(steps["rows"][0]["text"], "working");
    assert_eq!(steps["rows"][1]["text"], "safe summary");
    assert!(!steps.to_string().contains("private-reasoning"));
    let next = steps["next"].as_str().unwrap();
    let tail = sync(
        &fixture,
        thread,
        &format!("mode=process&key={group}&after={next}"),
    )
    .await;
    let command = &tail["rows"][0];
    assert!(command["text"].as_str().unwrap().len() <= 180);
    assert!(command.get("output").is_none());
    let previous = tail["previous"].as_str().unwrap();
    let head = sync(
        &fixture,
        thread,
        &format!("mode=process&key={group}&before={previous}"),
    )
    .await;
    assert_eq!(head["index"], steps["index"]);
    let version = command["version"].as_str().unwrap();
    let last = sync(
        &fixture,
        thread,
        &format!("mode=process&key={group}&after=latest&limit=1"),
    )
    .await;
    assert_eq!(last["index"], tail["index"]);
    let body = sync(
        &fixture,
        thread,
        &format!("mode=body&key={previous}&version={version}&offset=6000"),
    )
    .await;
    assert_eq!(body["activityOutputOffset"], 6);
    assert_eq!(body["text"], "中".repeat(1006));
    let start = page["range"]["start"].as_str().unwrap();
    let end = page["range"]["end"].as_str().unwrap();
    let missing = "000000000000000000000000-0";
    let range_query = format!(
        "mode=range&start={start}&end={end}&known={previous}:{version}&known={missing}:{version}"
    );
    let partial = sync(&fixture, thread, &format!("{range_query}&limit=1")).await;
    assert_eq!(partial["range"]["complete"], false);
    assert_eq!(partial["deleted"], json!([]));
    let exact = sync(&fixture, thread, &range_query).await;
    assert_eq!(exact["deleted"], json!([missing]));
}

#[tokio::test]
async fn codex_native_images_require_current_local_rollout_and_matching_media() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let bytes = b"\x89PNG\r\n\x1a\nfixture";
    let data = STANDARD.encode(bytes);
    let home = &fixture.service.profile.codex_home;
    let picture = home.join("private-view.png");
    let hidden = fixture.service.profile_root.join("private-foreign.png");
    std::fs::write(&picture, bytes).unwrap();
    std::fs::write(&hidden, bytes).unwrap();
    let view = |id: &str, turn: &str| {
        json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":thread,"turn_id":turn,
            "item":{"type":"ImageView","id":id,"path":url::Url::from_file_path(&picture).unwrap().to_string()}}})
    };
    append(
        &fixture,
        thread,
        [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"pictures"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[
            {"type":"input_text","text":"question"}, {"type":"input_image","image_url":format!("data:image/png;base64,{data}")},
            {"type":"image","path":picture}, {"type":"localImage","path":hidden},
            {"type":"localImage","path":"file://foreign/path.png"}]}}),
            view("invalid", "other-turn"),
            json!({"type":"response_item","payload":{"type":"ImageView","path":picture}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"missing","output":[{"type":"image","mimeType":"image/png","data":data}]}}),
            view("native", "pictures"),
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"capture","call_id":"a","input":"private-args"}}),
            json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"a","output":[
            {"type":"input_image","image_url":format!("data:image/png;base64,{data}")},
            {"type":"image","mimeType":"image/gif","data":data},
            {"type":"image","url":"https://example.invalid/x.png"},
            {"type":"localImage","path":picture}]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":thread,"turn_id":"pictures",
            "item":{"type":"Extension","kind":"image_gen.generation","status":"completed","savedPath":hidden,"result":data}}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":"ready"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"pictures"}}),
        ],
    );
    let page = sync(&fixture, thread, "turnLimit=1").await;
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "{page}");
    assert_eq!(rows[0]["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(rows[2]["kind"], "imageGeneration");
    assert_eq!(rows[3]["phase"], "final_answer");
    let group = rows[1]["processCursor"].as_str().unwrap();
    let steps = sync(&fixture, thread, &format!("mode=process&key={group}")).await;
    assert_eq!(steps["rows"].as_array().unwrap().len(), 2);
    let mut bodies = vec![];
    for step in steps["rows"].as_array().unwrap() {
        assert_eq!(step["attachments"], json!([]));
        let key = step["detailCursor"].as_str().unwrap();
        let version = step["version"].as_str().unwrap();
        let body = sync(
            &fixture,
            thread,
            &format!("mode=body&key={key}&version={version}"),
        )
        .await;
        assert!(!body.to_string().contains(&data));
        assert!(!body.to_string().contains("private-args"));
        assert!(!body.to_string().contains("file://"));
        assert!(body["attachments"][0].get("path").is_none());
        bodies.push(body);
    }
    assert_eq!(bodies[0]["attachments"][0]["type"], "localImage");
    assert_eq!(bodies[1]["attachments"].as_array().unwrap().len(), 2);
    let route = |item: &Value| {
        format!(
            "/api/sessions/{thread}/desktop-images/{}?host=local",
            item["desktopId"].as_str().unwrap()
        )
    };
    let native = route(&bodies[0]["attachments"][0]);
    let tool = route(&bodies[1]["attachments"][0]);
    let mismatch = route(&bodies[1]["attachments"][1]);
    for path in [
        &native,
        &tool,
        &route(&rows[0]["attachments"][0]),
        &route(&rows[2]["attachments"][0]),
    ] {
        let (status, headers, body) = raw_request(&fixture, Method::GET, path, &[], true).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers["content-type"], "image/png");
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(&body[..], bytes);
    }
    assert_eq!(
        raw_request(&fixture, Method::GET, &native, &[], false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    for path in [
        mismatch,
        tool.replace(&thread.to_string(), &Uuid::new_v4().to_string()),
        native.replace("local", "ssh"),
        format!("{tool}&path=other"),
    ] {
        assert!(
            !raw_request(&fixture, Method::GET, &path, &[], true)
                .await
                .0
                .is_success()
        );
    }
    std::fs::write(&picture, b"<svg/>").unwrap();
    assert_eq!(
        raw_request(&fixture, Method::GET, &native, &[], true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        raw_request(&fixture, Method::GET, &tool, &[], true).await.0,
        StatusCode::NOT_FOUND
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    fixture.service.set_codex_enabled(false).await.unwrap();
    fixture.service.set_codex_enabled(true).await.unwrap();
    assert_eq!(
        raw_request(&fixture, Method::GET, &tool, &[], true).await.0,
        StatusCode::NOT_FOUND
    );
    sync(&fixture, thread, "turnLimit=1").await;
    assert_eq!(
        raw_request(&fixture, Method::GET, &tool, &[], true).await.0,
        StatusCode::OK
    );
    append(
        &fixture,
        thread,
        [json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"more"}})],
    );
    assert_eq!(
        raw_request(&fixture, Method::GET, &tool, &[], true).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn cached_answers_keep_only_current_project_links_and_passive_usage() {
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let root = fixture.service.profile.codex_home.clone();
    let report = root.join("folder (1).md");
    std::fs::write(&report, "private-body").unwrap();
    let link = url::Url::from_file_path(&report).unwrap();
    let text = format!(
        "[report]({link}) [escape](../out.md) [remote](file://server/share/a) [web](https://example.org/)"
    );
    append(
        &fixture,
        thread,
        [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"read"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":"question"}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":512,"private":"private-field"},"model_context_window":2048}}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":text}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"read"}}),
        ],
    );
    let cold = sync(&fixture, thread, "turnLimit=1").await;
    assert_eq!(
        cold["meta"]["contextUsage"],
        json!({"usedTokens":512,"contextWindow":2048})
    );
    assert_eq!(cold["meta"]["connected"], false);
    assert_eq!(cold["meta"]["access"]["canSend"], false);
    assert_eq!(cold["index"][1]["phase"], "final_answer");
    assert!(cold["index"][1].get("forkable").is_none());
    assert_eq!(cold["files"].as_array().unwrap().len(), 1, "{cold}");
    assert_eq!(cold["files"][0]["scope"], "project");
    assert_eq!(cold["files"][0]["path"], "folder (1).md");
    assert!(!cold.to_string().contains("private-"));
    let query = format!(
        "turnLimit=1&ifVersion={}",
        cold["version"].as_str().unwrap()
    );
    let warm = sync(&fixture, thread, &query).await;
    assert_eq!(warm["rows"], json!([]));
    assert_eq!(warm["files"], cold["files"]);
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(sync(&fixture, thread, &query).await["files"], json!([]));
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    std::fs::remove_file(report).unwrap();
    assert_eq!(sync(&fixture, thread, &query).await["files"], json!([]));
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn strict_parameters_and_host_scoping_prevent_fallback_and_cross_session_reads() {
    let fixture = api_fixture_with_remote(None);
    seed_managed_ssh_hosts(
        &fixture,
        json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
    );
    let thread = Uuid::from_u128(0x200);
    seed_codex_history(&fixture, thread);
    let route = format!("/api/sessions/{thread}/sync");
    let request = Request::builder()
        .uri(&route)
        .header("host", "127.0.0.1:18765")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(fixture.service.clone())
            .oneshot(request)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for invalid in [
        "mode=range",
        "mode=watch&waitMs=8001",
        "mode=older&before=bad",
        "mode=body&offset=1",
        "mode=watch&indexOnly=1",
        "mode=recent&mode=recent",
        "limit=101",
        "offset=0",
        "entry=cli",
        "sessionId=other",
        "host=local&host=remote%3Aone",
        "host=unknown",
        "side=1",
        "indexOnly=true",
        "heldText=bad",
        "known=bad",
    ] {
        let (status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("{route}?{invalid}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    }
    let (status, remote) = api_request(
        &fixture,
        Method::GET,
        &format!("{route}?host=remote%3Aone"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{remote}");
    assert_eq!(remote["rows"][0]["text"], "Remote reply");
    assert_eq!(remote["meta"]["host"], "remote:one");
    assert_eq!(remote["meta"]["access"]["canSend"], false);
    assert!(remote["meta"].get("notificationRead").is_none());
    let key = remote["rows"][0]["key"].as_str().unwrap();
    for query in [
        format!("mode=body&key={key}"),
        format!("mode=process&key={key}"),
    ] {
        let (status, error) = api_request(
            &fixture,
            Method::GET,
            &format!("{route}?{query}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "sync_cursor_changed");
    }
    let reset = sync(&fixture, thread, &format!("mode=older&before={key}")).await;
    assert_eq!(reset["reset"], true);
    assert_eq!(reset["rows"], json!([]));
}

#[tokio::test]
async fn scan_is_single_use_bound_to_login_and_request_and_resets_after_append() {
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let page = sync(&fixture, thread, "turnLimit=1").await;
    let anchor = page["before"].as_str().unwrap();
    let query = format!("mode=older&limit=2&before={anchor}");
    append(&fixture, thread, (0..305).flat_map(|n| [
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":format!("t{n}")}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":format!("item {n}")}}),
    ]));
    let pending = sync(&fixture, thread, &query).await;
    assert_eq!(pending["pending"], true);
    let token = pending["scan"].as_str().unwrap();
    assert_eq!(token.len(), 32);
    let follow = format!("{query}&scan={token}");
    let changed_query = follow.replace("limit=2", "limit=3");
    assert_eq!(
        sync(&fixture, thread, &changed_query).await["scanReset"],
        true
    );
    let (other, _) = fixture
        .service
        .auth
        .create(
            &HeaderMap::new(),
            12,
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            LoginProof::VerifiedPassword,
        )
        .unwrap();
    let saved = std::mem::replace(&mut fixture.cookie, other.split(';').next().unwrap().into());
    assert_eq!(sync(&fixture, thread, &follow).await["scanReset"], true);
    fixture.cookie = saved;
    let older = sync(&fixture, thread, &follow).await;
    assert_eq!(older["rows"][0]["text"], "question-3");
    assert_eq!(sync(&fixture, thread, &follow).await["scanReset"], true);
    let pending = sync(&fixture, thread, &query).await;
    let token = pending["scan"].as_str().unwrap();
    append(
        &fixture,
        thread,
        [json!({"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"t304"}})],
    );
    assert_eq!(
        sync(&fixture, thread, &format!("{query}&scan={token}")).await["scanReset"],
        true
    );
    let latest = sync(&fixture, thread, "turnLimit=1").await;
    assert_eq!(latest["turns"][0]["status"], "interrupted");
}

#[tokio::test]
async fn claude_policy_checks_profile_and_session_and_never_writes_from_get() {
    let fixture = api_fixture(None);
    let project = fixture.service.claude.profile_dir().join("projects/test");
    std::fs::create_dir_all(&project).unwrap();
    let native = Uuid::new_v4();
    seed_codex_history(&fixture, native);
    let session = format!("claude:fixture:{native}");
    let route = format!("/api/desktop-sessions/claude/notifications?sessionId={session}");
    let body = json!({"requests":"on","completion":"off"});
    assert_eq!(
        api_request(&fixture, Method::POST, &route, body.clone())
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    std::fs::write(project.join(format!("{native}.jsonl")), b"{}\n").unwrap();
    for uri in [
        route.replace("fixture:", "other:"),
        format!("{route}&entry=other"),
        format!("{route}&host=remote"),
        format!("{route}&sessionId={session}"),
    ] {
        assert!(
            api_request(&fixture, Method::POST, &uri, body.clone())
                .await
                .0
                .is_client_error()
        );
    }
    for (method, expected) in [
        (Method::GET, StatusCode::BAD_REQUEST),
        (Method::POST, StatusCode::FORBIDDEN),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(&route)
            .header("host", "127.0.0.1:18765")
            .header("origin", "http://127.0.0.1:18765")
            .header("cookie", &fixture.cookie)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(
            router(fixture.service.clone())
                .oneshot(request)
                .await
                .unwrap()
                .status(),
            expected
        );
    }
    let (_, policy) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(policy["completion"], "inherit");
    let (status, saved) = api_request(&fixture, Method::POST, &route, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["notifyOnCompletion"], false);
    assert_eq!(
        api_request(&fixture, Method::GET, &route, Value::Null)
            .await
            .1,
        saved
    );
    let (_, codex) = api_request(
        &fixture,
        Method::GET,
        &format!("/api/sessions/{native}/notifications"),
        Value::Null,
    )
    .await;
    assert_eq!(codex["completion"], "inherit");
}

#[tokio::test]
async fn claude_project_requires_a_unique_primary_transcript_and_local_authority() {
    use std::io::Write;
    let mut fixture = api_fixture(None);
    let project = fixture._temp.path().join("workspace");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("report.md"), "visible project file").unwrap();
    let profile = fixture.service.claude.profile_dir();
    let path = super::transfer_browser::seed_claude(profile, &project).unwrap();
    let native = path.file_stem().unwrap().to_str().unwrap();
    let session = format!("claude:fixture:{native}");
    let endpoint = "/api/desktop-sessions/claude/workspace/preview";
    let url = format!("{endpoint}?sessionId={session}&scope=project&path=report.md");
    let request = Request::builder()
        .uri(&url)
        .header("host", "127.0.0.1:18765")
        .body(Body::empty())
        .unwrap();
    let response = router(fixture.service.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    drop(response);
    let (status, preview) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["text"], "visible project file");
    for bad in [
        url.replace("scope=project", "scope=host"),
        url.replace("fixture:", "other:"),
        url.replace("report.md", "..%2Freport.md"),
        format!("{url}&entry=other"),
        format!("{url}&host=remote"),
        format!("{url}&sessionId={session}"),
        format!(
            "/api/sessions/{native}/workspace/preview?sessionId={session}&scope=project&path=report.md"
        ),
    ] {
        assert!(
            api_request(&fixture, Method::GET, &bad, Value::Null)
                .await
                .0
                .is_client_error(),
            "{bad}"
        );
    }
    let page = fixture
        .service
        .claude
        .sync_history(&session, None, 1)
        .unwrap();
    assert_eq!(page.rows.len(), 26);
    assert!(page.rows.iter().all(|row| row.turn == "user-89"));
    assert_eq!(
        page.rows.iter().filter(|row| row.command.is_some()).count(),
        24
    );
    let (_, process) = api_request(
        &fixture,
        Method::GET,
        &format!("/api/desktop-sessions/claude/sync?sessionId={session}&turnLimit=1"),
        Value::Null,
    )
    .await;
    assert_eq!(process["turns"][0]["status"], "completed");
    assert_eq!(process["session"]["access"]["canSend"], false);
    let cursor = process["rows"][1]["processCursor"].as_str().unwrap();
    let (_, steps) = api_request(
        &fixture,
        Method::GET,
        &format!("/api/desktop-sessions/claude/sync?sessionId={session}&mode=process&key={cursor}"),
        Value::Null,
    )
    .await;
    assert_eq!(steps["rows"].as_array().unwrap().len(), 20);
    assert!(!steps.to_string().contains("private-args"));
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::GET, &url, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    for sidechain in [true, false] {
        writeln!(file, "{}", json!({"type":"user","sessionId":native,"cwd":"/another-project", "isSidechain":sidechain})).unwrap();
        let status = api_request(&fixture, Method::GET, &url, Value::Null)
            .await
            .0;
        assert_eq!(
            status,
            if sidechain {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            }
        );
    }
    assert!(fixture.service.live_sessions.read().await.is_empty());
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn claude_late_duration_updates_the_same_read_only_reply() {
    let fixture = api_fixture(None);
    let project = fixture.service.claude.profile_dir().join("projects/test");
    std::fs::create_dir_all(&project).unwrap();
    let native = Uuid::new_v4();
    let file = project.join(format!("{native}.jsonl"));
    let question = json!({"type":"user","uuid":"q","sessionId":native,"cwd":"C:/repo","message":{"role":"user","content":"hello"}});
    let answer = json!({"type":"assistant","uuid":"a","sessionId":native,
        "message":{"role":"assistant","content":"reply","stop_reason":"end_turn"}});
    let duration = json!({"type":"system","subtype":"turn_duration","sessionId":native,
        "parentUuid":"a","timestamp":1767225725000_u64,"durationMs":125000});
    let path = format!("/api/desktop-sessions/claude/sync?sessionId=claude:fixture:{native}");
    std::fs::write(&file, format!("{question}\n{answer}\n")).unwrap();
    let (status, first) = api_request(&fixture, Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert!(first["turns"][0].get("completedAt").is_none());
    use std::io::Write;
    let mut out = std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap();
    writeln!(out, "{duration}").unwrap();
    drop(out);
    let (status, timed) = api_request(&fixture, Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{timed}");
    assert_eq!(timed["readOnly"], true);
    assert_eq!(timed["turns"][0]["status"], "completed");
    assert_eq!(timed["turns"][0]["startedAt"], 1767225600000_u64);
    assert_eq!(timed["turns"][0]["completedAt"], 1767225725000_u64);
    assert_eq!(timed["rows"][1]["key"], first["rows"][1]["key"]);
    assert_eq!(timed["rows"][1]["version"], first["rows"][1]["version"]);
    assert_ne!(timed["version"], first["version"]);
}

#[tokio::test]
async fn claude_sync_preserves_profile_isolation_and_unicode_body_offsets() {
    let fixture = api_fixture(None);
    let project = fixture.service.claude.profile_dir().join("projects/test");
    std::fs::create_dir_all(&project).unwrap();
    let native = Uuid::new_v4();
    let session = format!("claude:fixture:{native}");
    let path = project.join(format!("{native}.jsonl"));
    let lines = [
        json!({"type":"user","uuid":"u1","cwd":"C:/repo","message":{"role":"user","content":"first"}}),
        json!({"type":"assistant","uuid":"a1","cwd":"C:/repo","message":{"role":"assistant","content":"answer"}}),
        json!({"type":"user","uuid":"u2","cwd":"C:/repo","message":{"role":"user","content":"second"}}),
        json!({"type":"assistant","uuid":"side","isSidechain":true,"message":{"role":"assistant","content":"private-side"}}),
        json!({"type":"assistant","uuid":"a2","cwd":"C:/repo","message":{"role":"assistant","content":"界".repeat(6010)}}),
    ];
    std::fs::write(
        path,
        lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let path = format!("/api/desktop-sessions/claude/sync?sessionId={session}");
    let (status, page) = api_request(
        &fixture,
        Method::GET,
        &format!("{path}&turnLimit=1"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["readOnly"], true);
    assert_eq!(page["session"]["id"], session);
    assert_eq!(page["session"]["access"]["canSend"], false);
    assert_eq!(page["rows"].as_array().unwrap().len(), 2);
    assert_eq!(page["rows"][0]["text"], "second");
    assert!(!page.to_string().contains("private-side"));
    let answer = &page["rows"][1];
    assert_eq!(answer["turnId"], "u2");
    assert_eq!(answer["text"].as_str().unwrap().len(), 6000);
    let key = answer["key"].as_str().unwrap();
    let version = answer["version"].as_str().unwrap();
    let (status, body) = api_request(
        &fixture,
        Method::GET,
        &format!("{path}&mode=body&key={key}&version={version}&offset=6000"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["text"], "界".repeat(10));
    let (status, _) = api_request(
        &fixture,
        Method::GET,
        &format!("{path}&entry=claude%3Aother"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn deepseek_history_is_bound_to_the_selected_plugin_session_and_generation() {
    use super::transfer_browser::{seed_deepseek, start_deepseek, stop_deepseek};
    use bridge_providers::deepseek::Pinned;

    let mut fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("report.md"), "project file").unwrap();
    let host = seed_deepseek(root, &project, false).await.unwrap();
    let binding = root.join("home/profiles/selected/codex-mobile-bridge/binding.json");
    let pinned = Pinned::read(&binding).unwrap();
    let id = Uuid::new_v5(&pinned.instance_id, b"session-one");
    let child = Uuid::new_v5(&pinned.instance_id, b"child");
    let archived = Uuid::new_v5(&pinned.instance_id, b"archived");
    let base = "/api/desktop-sessions/deepseek";
    let accounts = format!("{base}/accounts");
    let catalog = format!("{base}/account?refresh=true");
    let list = format!("{base}/list");
    let detail = format!("{base}/detail?sessionId={id}&historyLimit=100");
    let sync = format!("{base}/sync?sessionId={id}&turnLimit=1");
    let file = format!("{base}/workspace/preview?sessionId={id}&scope=project&path=report.md");
    let clients = "/api/clients";
    let enable = json!({"provider":"deepseek","enabled":true});
    let disable = json!({"provider":"deepseek","enabled":false});
    for route in [&list, &detail, &sync, &file, &accounts, &catalog] {
        assert_eq!(
            api_request(&fixture, Method::GET, route, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::POST, clients, enable.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let mut override_path = enable.clone();
    override_path["home"] = json!(binding);
    assert_eq!(
        api_request(&fixture, Method::POST, clients, override_path)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        raw_request(&fixture, Method::POST, clients, &[], true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, inventory) = api_request(&fixture, Method::POST, clients, enable.clone()).await;
    assert_eq!(status, StatusCode::OK, "{inventory}");
    assert!(!inventory.to_string().contains("binding.json"));
    let saved = fixture
        .service
        .directory
        .read()
        .unwrap()
        .deepseek_history_identity;
    assert_eq!(saved, Some(pinned.identity().unwrap()));
    assert!(
        deepseek::History::from_binding(&binding, saved.clone())
            .current()
            .is_some()
    );
    assert!(
        deepseek::History::from_binding(&binding, Some("other".into()))
            .current()
            .is_none()
    );
    assert_eq!(
        raw_request(&fixture, Method::GET, &list, &[], false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, data) = api_request(&fixture, Method::GET, &list, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let rows = data["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], id.to_string());
    assert_eq!(rows[1]["archived"], true);
    assert_eq!(rows[0]["access"]["canSend"], false);
    assert_eq!(rows[0]["capabilities"]["approve"], false);
    assert!(!data.to_string().contains("private-"));
    let (code, panel) = api_request(&fixture, Method::GET, &accounts, Value::Null).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(panel["activeId"], "deepseek-account");
    assert_eq!(panel["canSwitch"], false);
    assert!(!panel.to_string().contains("credential"));
    let (code, models) = api_request(&fixture, Method::GET, &catalog, Value::Null).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        models["groups"][0]["models"][0]["id"],
        "deepseek-account/fixture"
    );
    assert_eq!(panel["modelCatalogIdentity"], models["cache"]["identity"]);
    assert_eq!(
        api_request(
            &fixture,
            Method::POST,
            &accounts,
            json!({"action":"switch"})
        )
        .await
        .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    for invalid in [
        format!("{accounts}?refresh=true"),
        format!("{catalog}&entry=another"),
        detail.replace(&id.to_string(), &child.to_string()),
        file.replace(&id.to_string(), &archived.to_string()),
        file.replace("report.md", "../report.md"),
        file.replace("scope=project", "scope=host"),
        format!("{sync}&host=remote"),
        format!("{detail}&entry=other"),
        format!("{list}?binding=other"),
    ] {
        assert!(
            !api_request(&fixture, Method::GET, &invalid, Value::Null)
                .await
                .0
                .is_success(),
            "{invalid}"
        );
    }
    let (status, data) = api_request(&fixture, Method::GET, &sync, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    assert_eq!(data["session"]["access"]["workspaceScope"], "project");
    assert_eq!(data["rows"][0]["text"], "Question 89");
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    for route in [&accounts, &catalog] {
        assert_eq!(
            api_request(&fixture, Method::GET, route, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;

    let (status, _, bytes) = raw_request(&fixture, Method::GET, &detail, &[], true).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&bytes).contains("private-"));
    let recent: Value = serde_json::from_slice(&bytes).unwrap();
    let before = recent["history"]["before"].as_str().unwrap();
    let older = format!("{detail}&historyBefore={before}");
    let (status, page) = api_request(&fixture, Method::GET, &older, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["history"]["revision"], recent["history"]["revision"]);
    assert_eq!(page["history"]["hasMore"], false);
    assert!(!page.to_string().contains("private-"));
    let reference = page["messages"][1]["attachments"][0]["desktopId"]
        .as_str()
        .unwrap();
    let image = format!("{base}/images/{reference}?sessionId={id}");
    let (status, headers, bytes) = raw_request(&fixture, Method::GET, &image, &[], true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(bytes.len(), 68);
    let other_image = image.replace(&id.to_string(), &archived.to_string());
    assert_eq!(
        api_request(&fixture, Method::GET, &other_image, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    stop_deepseek(host).await.unwrap();
    let reloaded = start_deepseek(root).await.unwrap();
    let (code, refreshed) = api_request(&fixture, Method::GET, &catalog, Value::Null).await;
    assert_eq!(code, StatusCode::OK);
    assert_ne!(models["cache"]["identity"], refreshed["cache"]["identity"]);
    assert_eq!(
        api_request(&fixture, Method::GET, &older, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(
        !api_request(&fixture, Method::GET, &image, Value::Null)
            .await
            .0
            .is_success()
    );
    let (status, latest) = api_request(
        &fixture,
        Method::GET,
        &format!("{base}/detail?sessionId={id}&historyLimit=2"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stale = format!(
        "{detail}&historyBefore={}",
        latest["history"]["before"].as_str().unwrap()
    );
    assert_eq!(
        api_request(&fixture, Method::POST, clients, disable)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &sync, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, clients, enable).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &stale, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &image, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    std::fs::rename(&binding, binding.with_file_name("previous.json")).unwrap();
    assert_eq!(
        api_request(&fixture, Method::GET, &list, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    stop_deepseek(reloaded).await.unwrap();
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn antigravity_tasks_are_read_only_and_scoped_to_the_parent_and_surface() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    super::transfer_browser::seed_antigravity(root, &project).unwrap();
    let main = "12345678-1234-4234-9234-123456789012";
    let child = "22345678-1234-4234-9234-123456789012";
    let id = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("antigravity:app:{main}").as_bytes(),
    );
    let url = format!("/api/desktop-sessions/antigravity/tasks?sessionId={id}");
    assert_eq!(
        api_request(&fixture, Method::GET, &url, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    fixture
        .service
        .antigravity
        .set_enabled(&fixture.service, true)
        .await
        .unwrap();
    assert_eq!(
        raw_request(&fixture, Method::GET, &url, &[], false).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, value) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let rows = value["tasks"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|task| task["cancellable"] == false && task["status"] != "running")
    );
    for (task, marker) in [
        ("swarm%3Aboard", "Checked the report"),
        ("bg%3A12", "Build output"),
        (child, "Review complete"),
    ] {
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("{url}&id={task}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert!(value.to_string().contains(marker));
        assert!(!value.to_string().contains("private-"));
    }
    for suffix in [
        "&id=bg:12&id=bg:12",
        "&id=../other",
        "&id=bg:99",
        "&entry=other",
        "&id=",
        "&host=local",
    ] {
        assert!(
            !api_request(
                &fixture,
                Method::GET,
                &format!("{url}{suffix}"),
                Value::Null
            )
            .await
            .0
            .is_success()
        );
    }
    let store = bridge_providers::antigravity::Store::new(root);
    let watched = [id.to_string()];
    let before = store.watched_revision(&[], &watched).unwrap();
    let path = root.join(".gemini/antigravity");
    std::fs::write(
        path.join(format!("brain/{main}/.system_generated/tasks/task-12.log")),
        "updated",
    )
    .unwrap();
    assert_ne!(store.watched_revision(&[], &watched).unwrap(), before);
    let db = rusqlite::Connection::open(path.join("conversation_summaries.db")).unwrap();
    db.execute("UPDATE conversation_summaries SET parent_conversation_id='different' WHERE conversation_id=?1",[child]).unwrap();
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            &format!("{url}&id={child}"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    fixture
        .service
        .antigravity
        .set_enabled(&fixture.service, false)
        .await
        .unwrap();
    assert_eq!(
        api_request(&fixture, Method::GET, &url, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
#[cfg(any(windows, target_os = "linux"))]
async fn antigravity_native_catalog_requires_local_management_and_a_live_owner()
-> anyhow::Result<()> {
    let Some(native) = super::native_fixture::Fixture::start()? else {
        return Ok(());
    };
    let mut fixture =
        super::api_fixture_with_native_home(tempfile::tempdir()?, None, Some(&native.home));
    let route = format!(
        "/api/desktop-sessions/antigravity/catalog?sessionId={}&section=models&refresh=true",
        native.id
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &route, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let enable = json!({"provider":"antigravity","enabled":true});
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        raw_request(&fixture, Method::GET, &route, &[], false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::GET, &route, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    for suffix in ["&entry=cli", "&host=ssh", "&port=1212"] {
        assert_eq!(
            api_request(
                &fixture,
                Method::GET,
                &format!("{route}{suffix}"),
                Value::Null
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let server = native.serve(false)?;
    let (status, catalog) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    super::native_fixture::check_catalog(&catalog);
    server.join().unwrap();
    let server = native.serve(true)?;
    assert_eq!(
        api_request(&fixture, Method::GET, &route, Value::Null)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    server.join().unwrap();
    Ok(())
}

#[tokio::test]
async fn antigravity_history_requires_local_enablement_and_session_bound_project() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("report.md"), "project file").unwrap();
    super::transfer_browser::seed_antigravity(root, &project).unwrap();
    let id = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        b"antigravity:app:12345678-1234-4234-9234-123456789012",
    );
    let list = "/api/desktop-sessions/antigravity/list";
    let detail = format!("/api/desktop-sessions/antigravity/detail?sessionId={id}&historyLimit=2");
    let sync = format!("/api/desktop-sessions/antigravity/sync?sessionId={id}&turnLimit=1");
    let file = format!(
        "/api/desktop-sessions/antigravity/workspace/preview?sessionId={id}&scope=project&path=report.md"
    );
    let enable = json!({"provider":"antigravity","enabled":true});
    for route in [list, &detail, &sync, &file] {
        assert_eq!(
            api_request(&fixture, Method::GET, route, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let (status, inventory) =
        api_request(&fixture, Method::POST, "/api/clients", enable.clone()).await;
    assert_eq!(status, StatusCode::OK, "{inventory}");
    let old = fixture.service.antigravity.current().unwrap();
    assert_eq!(
        fixture
            .service
            .directory
            .read()
            .unwrap()
            .antigravity_history_identity
            .as_ref(),
        Some(&old.identity)
    );
    let (status, data) = api_request(&fixture, Method::GET, list, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let row = &data["sessions"][0];
    assert_eq!(row["id"], id.to_string());
    assert_eq!(row["backend"], "cli");
    assert_eq!(row["surfaceDirKey"], "app");
    assert_eq!(row["access"]["canSend"], false);
    assert!(row.get("surfaceRoot").is_none());
    let (status, data) = api_request(&fixture, Method::GET, &detail, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    assert_eq!(data["messages"][1]["text"], "Answer 89");
    assert_eq!(data["history"]["hasMore"], true);
    assert!(!data.to_string().contains("private-"));
    let (status, data) = api_request(&fixture, Method::GET, &sync, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    assert_eq!(data["session"]["access"]["workspaceScope"], "project");
    assert_eq!(data["rows"][0]["text"], "Question 89");
    assert!(!data.to_string().contains("private-"));
    let reference = data["rows"][0]["attachments"][0]["desktopId"]
        .as_str()
        .unwrap();
    assert_eq!(reference.len(), 64);
    let image = format!("/api/desktop-sessions/antigravity/images/{reference}?sessionId={id}");
    assert_eq!(
        raw_request(&fixture, Method::GET, &image, &[], false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, headers, bytes) = raw_request(&fixture, Method::GET, &image, &[], true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["content-disposition"], "inline");
    assert!(
        headers["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert_eq!(bytes.len(), 68);
    let (_, headers, _) = raw_request(
        &fixture,
        Method::GET,
        &format!("{image}&download=1&variant=original"),
        &[],
        true,
    )
    .await;
    assert_eq!(headers["content-disposition"], "attachment; filename=image");
    assert_eq!(
        raw_request(
            &fixture,
            Method::GET,
            &format!("{image}&download=1&variant=other"),
            &[],
            true
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        raw_request(&fixture, Method::GET, &image, &[], true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    std::fs::write(project.join("fixture.png"), b"<svg/>").unwrap();
    assert_eq!(
        raw_request(&fixture, Method::GET, &image, &[], true)
            .await
            .0,
        StatusCode::BAD_GATEWAY
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    for invalid in [
        format!("{sync}&host=remote"),
        format!("{detail}&entry=other"),
        format!("{sync}&sessionId={id}"),
        file.replace("scope=project", "scope=host"),
        file.replace("report.md", "../report.md"),
        detail.replace(&id.to_string(), "12345678-1234-4234-9234-123456789012"),
    ] {
        assert!(
            !api_request(&fixture, Method::GET, &invalid, Value::Null)
                .await
                .0
                .is_success(),
            "{invalid}"
        );
    }
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    let folder = root.join(".gemini/antigravity");
    std::fs::rename(&folder, root.join(".gemini/previous")).unwrap();
    super::transfer_browser::seed_antigravity(root, &project).unwrap();
    assert_eq!(
        api_request(&fixture, Method::GET, &sync, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let disable = json!({"provider":"antigravity","enabled":false});
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", disable)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        api_request(&fixture, Method::GET, list, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable)
            .await
            .0,
        StatusCode::OK
    );
    assert!(!fixture.service.antigravity.active(old.generation));
    assert_eq!(
        raw_request(&fixture, Method::GET, &image, &[], true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn zcode_reads_only_visible_local_rows_and_rechecks_enablement_and_project() {
    let mut fixture = api_fixture(None);
    let root = fixture._temp.path();
    let project = root.join("work");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("report.md"), "visible project file").unwrap();
    super::transfer_browser::seed_zcode(root, &project).unwrap();
    let id = "12345678-1234-4234-9234-123456789012";
    let uri = format!("/api/desktop-sessions/zcode/sync?sessionId={id}&turnLimit=1");
    let file = format!(
        "/api/desktop-sessions/zcode/workspace/preview?sessionId={id}&scope=project&path=report.md"
    );
    let enable = json!({"provider":"zcode","enabled":true});
    let missing_csrf = Request::builder()
        .method(Method::POST)
        .uri("/api/clients")
        .header("host", "127.0.0.1:18765")
        .header("origin", "http://127.0.0.1:18765")
        .header("cookie", &fixture.cookie)
        .header("content-type", "application/json")
        .body(Body::from(enable.to_string()))
        .unwrap();
    assert_eq!(
        router(fixture.service.clone())
            .oneshot(missing_csrf)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &uri, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, inventory) =
        api_request(&fixture, Method::POST, "/api/clients", enable.clone()).await;
    assert_eq!(status, StatusCode::OK, "{inventory}");
    let client = inventory["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "zcode")
        .unwrap();
    assert_eq!(client["historyAvailable"], true);
    let enabled = fixture.service.zcode.current().unwrap();
    fixture.service.set_codex_enabled(false).await.unwrap();
    let saved = fixture.service.directory.read().unwrap();
    assert_eq!(
        saved.zcode_history_identity.as_deref(),
        Some(enabled.identity.as_str())
    );
    let db = rusqlite::Connection::open(root.join(".zcode/cli/db/db.sqlite")).unwrap();
    db.execute_batch(r#"PRAGMA journal_mode=WAL;
        INSERT INTO message VALUES('hidden','12345678-1234-4234-9234-123456789012',999,999,'{"role":"user","semantics":{"uiVisibility":"model"}}');
        INSERT INTO part VALUES('hidden','12345678-1234-4234-9234-123456789012','hidden',0,0,'{"type":"text","text":"private-model"}');
        INSERT INTO part VALUES('private','12345678-1234-4234-9234-123456789012','out-89',1,0,'{"type":"text","text":"private-part","metadata":{"visibility":"hidden"}}');
        INSERT INTO part VALUES('other','other','out-89',2,0,'{"type":"text","text":"private-other"}');
        UPDATE part SET data='{"type":"text","text":"WAL answer"}' WHERE id='out-89';"#).unwrap();
    let (status, value) = api_request(&fixture, Method::GET, &uri, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["readOnly"], true);
    assert_eq!(value["session"]["access"]["canSend"], false);
    assert_eq!(value["session"]["runtimeKnown"], false);
    assert_eq!(value["session"]["access"]["workspaceScope"], "project");
    assert_eq!(value["rows"][2]["text"], "WAL answer");
    assert_eq!(value["rows"][2]["turnStatus"], "completed");
    assert_eq!(value["rows"][2]["effort"], "high");
    assert!(!value.to_string().contains("private-"));
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    for invalid in [
        format!("{uri}&host=remote"),
        format!("{uri}&entry=other"),
        format!("{uri}&sessionId={id}"),
        file.replace("scope=project", "scope=host"),
        file.replace("/zcode/", "/claude/"),
        file.replace("report.md", "../report.md"),
    ] {
        assert!(
            !api_request(&fixture, Method::GET, &invalid, Value::Null)
                .await
                .0
                .is_success(),
            "{invalid}"
        );
    }
    let path = format!("/api/desktop-sessions/zcode/detail?sessionId={id}&historyLimit=2");
    let (status, detail) = api_request(&fixture, Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["messages"][1]["text"], "WAL answer");
    assert_eq!(detail["history"]["before"], "in-89");
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            &format!("{path}&historyBefore=in-89"),
            Value::Null
        )
        .await
        .1["messages"][0]["id"],
        "in-88"
    );
    assert_eq!(
        api_request(
            &fixture,
            Method::GET,
            &format!("{path}&historyBefore=missing"),
            Value::Null
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (_, lan) = api_request(&fixture, Method::GET, &uri, Value::Null).await;
    assert!(lan["session"]["access"]["workspaceScope"].is_null());
    assert_eq!(lan["files"], json!([]));
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    db.execute("UPDATE session SET directory='wrong'", [])
        .unwrap();
    assert_eq!(
        api_request(&fixture, Method::GET, &uri, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &file, Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let disable = json!({"provider":"zcode","enabled":false});
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", disable)
            .await
            .0,
        StatusCode::OK
    );
    assert!(!fixture.service.zcode.active(enabled.generation));
    assert_eq!(
        api_request(&fixture, Method::GET, &uri, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert!(!fixture.service.directory.read().unwrap().codex_enabled);
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn zcode_rejects_replaced_directories_and_invalidates_old_readers() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    super::transfer_browser::seed_zcode(root, root).unwrap();
    fixture.service.set_zcode_enabled(true).await.unwrap();
    let old = fixture.service.zcode.current().unwrap();
    let folder = root.join(".zcode/cli/db");
    let previous = root.join(".zcode/cli/old");
    std::fs::rename(&folder, &previous).unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(previous.join("db.sqlite"), folder.join("db.sqlite")).unwrap();
    let list = "/api/desktop-sessions/zcode/list";
    assert_eq!(
        api_request(&fixture, Method::GET, list, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    fixture.service.set_zcode_enabled(false).await.unwrap();
    fixture.service.set_zcode_enabled(true).await.unwrap();
    assert!(!fixture.service.zcode.active(old.generation));
    let (status, listing) = api_request(&fixture, Method::GET, list, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listing["sessions"][0]["title"], "Transfer HTTP fixture");
    let index = rusqlite::Connection::open(root.join(".zcode/v2/tasks-index.sqlite")).unwrap();
    for change in [
        "host_id='remote'",
        "host_id='local',provider='other'",
        "provider='glm',deleted=1",
        "deleted=0,workspace_identity='other'",
    ] {
        index
            .execute(&format!("UPDATE tasks SET {change}"), [])
            .unwrap();
        assert_eq!(
            api_request(&fixture, Method::GET, list, Value::Null)
                .await
                .1["sessions"],
            json!([])
        );
    }
}

#[tokio::test]
async fn watch_drops_authorization_when_logged_out_during_a_read() {
    let fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let page = sync(&fixture, thread, "mode=watch").await;
    let endpoint = format!(
        "/api/sessions/{thread}/sync?mode=watch&waitMs=3000&ifVersion={}",
        page["version"].as_str().unwrap()
    );
    let read = api_request(&fixture, Method::GET, &endpoint, Value::Null);
    let logout = async {
        tokio::time::sleep(Duration::from_millis(40)).await;
        let (status, _) = api_request(&fixture, Method::POST, "/api/logout", json!({})).await;
        assert_eq!(status, StatusCode::OK);
        fixture.service.updates.invalidate_session(thread);
    };
    let ((status, body), _) = tokio::join!(read, logout);
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body.get("version").is_none());
}
