use super::*;

fn seed_review(fixture: &ApiFixture, thread: Uuid) -> String {
    seed_codex_history(fixture, thread);
    let content = "😀界".repeat(12_000);
    append(
        fixture,
        thread,
        [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"review"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":"Review recorded files"}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","status":"completed","metadata":{"secret":"must-not-leak"},"changes":[
                    {"path":"added.rs","kind":{"type":"add"},"diff":content},
                    {"path":"deleted.txt","kind":{"type":"delete"},"diff":"saved old content\n"},
                    {"path":"edited.txt","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-before\n+middle\n"}
            ]}}}),
            json!({"type":"response_item","payload":{"type":"fileChange","status":"completed","changes":[
                {"path":"edited.txt","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-middle\n+after\n"}
            ]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":"Recorded files are ready"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"review"}}),
        ],
    );
    content
}

fn summary(page: &Value) -> Value {
    page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["role"] == "fileChanges")
        .expect("original file review row")
        .clone()
}

fn query(row: &Value, index: usize, offset: usize) -> String {
    format!(
        "mode=body&key={}&version={}&fileIndex={index}&offset={offset}",
        row["key"].as_str().unwrap(),
        row["version"].as_str().unwrap()
    )
}

#[tokio::test]
async fn claude_edit_receipts_bind_the_turn_and_historical_context() {
    let fixture = api_fixture(None);
    let root = fixture.service.claude.profile_dir().join("projects/test");
    std::fs::create_dir_all(&root).unwrap();
    let native = Uuid::new_v4();
    let id = format!("claude:fixture:{native}");
    let url = format!("/api/desktop-sessions/claude/sync?sessionId={id}");
    let path = root.join(format!("{native}.jsonl"));
    let question = json!({"type":"user","uuid":"q","sessionId":native,"cwd":"C:/repo","message":{"content":"read"}});
    let call = json!({"type":"assistant","uuid":"tool","sessionId":native,"message":{"content":[
        {"type":"tool_use","id":"op","name":"Edit","input":{"file_path":"src/history.rs"}}]}});
    let receipt = json!({"type":"user","uuid":"result","sessionId":native,"message":{"content":[
        {"type":"tool_result","tool_use_id":"op","is_error":false,"content":"ok"}]},
        "toolUseResult":{"filePath":"src/history.rs","originalFile":"first\nold\nlast\n",
        "structuredPatch":[{"oldStart":2,"newStart":2,"oldLines":1,"newLines":1,"lines":["-old","+changed"]}]}});
    let answer = json!({"type":"assistant","uuid":"done","sessionId":native,"message":{"content":"done","stop_reason":"end_turn"}});
    let save = |lines: &[&Value]| {
        std::fs::write(
            &path,
            lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap()
    };
    save(&[&question, &call, &receipt, &answer]);
    // A remote helper still returns its original text/command-only contract.
    let public = fixture.service.claude.sync_history(&id, None, 10).unwrap();
    assert_eq!(public.rows.len(), 2);
    let (status, page) = api_request(&fixture, Method::GET, &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let row = summary(&page);
    assert!(!page.to_string().contains("originalFile"));
    assert!(!page.to_string().contains("+changed"));
    let context = format!("{url}&{}&fileContext=1", query(&row, 0, 0));
    let (status, lines) = api_request(&fixture, Method::GET, &context, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lines["text"], "first\nlast\n");
    assert!(lines["next"].is_null());
    for suffix in ["&path=other", "&fileContext=1", "&fileIndex=1"] {
        assert_eq!(
            api_request(
                &fixture,
                Method::GET,
                &format!("{context}{suffix}"),
                Value::Null
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let mut corrected = receipt.clone();
    corrected["toolUseResult"]["originalFile"] = json!("other\nold\nlast\n");
    save(&[&question, &call, &corrected, &answer]);
    assert_eq!(
        api_request(&fixture, Method::GET, &context, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    corrected["toolUseResult"]["originalFile"] = json!("other\nwrong\nlast\n");
    save(&[&question, &call, &corrected, &answer]);
    let updated = summary(
        &api_request(&fixture, Method::GET, &url, Value::Null)
            .await
            .1,
    );
    let patch = format!("{url}&{}", query(&updated, 0, 0));
    let (_, body) = api_request(&fixture, Method::GET, &patch, Value::Null).await;
    assert!(body["available"] == true && body.get("context").is_none());
    let mut wrong = receipt.clone();
    wrong["toolUseResult"]["filePath"] = json!("other.rs");
    let mut failed = receipt.clone();
    failed["message"]["content"][0]["is_error"] = json!(true);
    let mut truncated = receipt.clone();
    truncated["toolUseResult"]["structuredPatch"][0]["oldLines"] = json!(2);
    let mut next = question.clone();
    next["uuid"] = json!("second");
    for events in [
        vec![&question, &call, &wrong, &answer],
        vec![&question, &call, &failed, &answer],
        vec![&question, &call, &truncated, &answer],
        vec![&question, &call, &call, &receipt, &answer],
        vec![&question, &call, &receipt, &receipt, &answer],
        vec![&question, &call, &next, &receipt, &answer],
        vec![&question, &call, &receipt],
    ] {
        save(&events);
        let (status, page) = api_request(&fixture, Method::GET, &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(!page.to_string().contains("fileSummary"));
    }
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn recorded_file_summary_and_unicode_patch_use_the_existing_workbench_contract() {
    let fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    let content = seed_review(&fixture, thread);
    let page = sync(&fixture, thread, "turnLimit=1").await;
    let row = summary(&page);
    assert_eq!(page["rows"].as_array().unwrap().last().unwrap(), &row);
    assert_eq!(
        row["fileSummary"],
        json!({"count":3,"added":3,"removed":3,"basis":"recorded","files":[
            {"path":"added.rs","added":1,"removed":0},
            {"path":"deleted.txt","added":0,"removed":1},
            {"path":"edited.txt","added":2,"removed":2}
        ]})
    );
    let wire = page.to_string();
    assert!(!wire.contains("must-not-leak"));
    assert!(!wire.contains("saved old content"));
    assert!(row.get("cursor").is_none() && row.get("sources").is_none());
    let index = sync(&fixture, thread, "turnLimit=1&indexOnly=1").await;
    assert!(
        index["index"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["fileSummary"] == row["fileSummary"])
    );
    let mut text = String::new();
    let mut offset = 0;
    loop {
        let body = sync(&fixture, thread, &query(&row, 0, offset)).await;
        assert_eq!(body["available"], true);
        assert_eq!(body["offset"], offset);
        assert_eq!(body["fileIndex"], 0);
        assert_eq!(body["context"], json!({"gaps":[0,0],"complete":true}));
        let part = body["text"].as_str().unwrap();
        assert!(part.chars().count() <= 16_000);
        text.push_str(part);
        match body["next"].as_u64() {
            Some(next) => {
                assert_eq!(next as usize, offset + part.chars().count());
                offset = next as usize;
            }
            None => break,
        }
    }
    assert_eq!(
        text,
        format!("@@ -0,0 +1,1 @@\n+{content}\n\\ No newline at end of file\n")
    );
    let deleted = sync(&fixture, thread, &query(&row, 1, 0)).await;
    assert_eq!(deleted["text"], "@@ -1,1 +0,0 @@\n-saved old content\n");
    let edited = sync(&fixture, thread, &query(&row, 2, 0)).await;
    assert_eq!(
        edited["text"],
        "@@ -1 +1 @@\n-before\n+middle\n\n@@ -1 +1 @@\n-middle\n+after\n"
    );
    assert!(edited.get("context").is_none());
    let warm = sync(
        &fixture,
        thread,
        &format!(
            "{}&ifVersion={}",
            query(&row, 2, 0),
            row["version"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(warm["notModified"], true);
    assert!(warm.get("text").is_none());
    assert!(fixture.service.live_sessions.read().await.is_empty());
    assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
}

#[tokio::test]
async fn file_indices_versions_and_login_do_not_authorize_paths_or_other_sessions() {
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_review(&fixture, thread);
    let row = summary(&sync(&fixture, thread, "turnLimit=1").await);
    for (request, status) in [
        (query(&row, 3, 0), StatusCode::BAD_REQUEST),
        (
            query(&row, 0, 0).replace(row["version"].as_str().unwrap(), &"0".repeat(24)),
            StatusCode::CONFLICT,
        ),
        (
            format!("mode=body&key={}&fileIndex=0", row["key"].as_str().unwrap()),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{}&path=outside", query(&row, 0, 0)),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let path = format!("/api/sessions/{thread}/sync?host=local&{request}");
        assert_eq!(
            api_request(&fixture, Method::GET, &path, Value::Null)
                .await
                .0,
            status,
            "{request}"
        );
    }
    let other = Uuid::new_v4();
    let root = &fixture.service.profile.codex_home;
    let path = root.join("sessions").join(format!("{other}.jsonl"));
    let saved =
        std::fs::read_to_string(root.join("sessions").join(format!("{thread}.jsonl"))).unwrap();
    std::fs::write(
        &path,
        saved.replace(&thread.to_string(), &other.to_string()),
    )
    .unwrap();
    rusqlite::Connection::open(root.join("state_fixture.sqlite")).unwrap().execute(
        "INSERT INTO threads SELECT ?1,cwd,archived,?2,updated_at,title,source,model_provider FROM threads WHERE id=?3",
        rusqlite::params![other.to_string(),path.to_string_lossy(),thread.to_string()],
    ).unwrap();
    let path = format!(
        "/api/sessions/{other}/sync?host=local&{}",
        query(&row, 0, 0)
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &path, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let cookie = std::mem::take(&mut fixture.cookie);
    let path = format!(
        "/api/sessions/{thread}/sync?host=local&{}",
        query(&row, 0, 0)
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &path, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    fixture.cookie = cookie;
    assert_eq!(
        sync(&fixture, thread, &query(&row, 0, 0)).await["available"],
        true
    );
}

#[tokio::test]
async fn active_turns_hide_cached_reviews_and_same_count_patch_edits_change_the_version() {
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_review(&fixture, thread);
    let cold = sync(&fixture, thread, "turnLimit=1").await;
    let row = summary(&cold);
    let path = fixture
        .service
        .profile
        .codex_home
        .join("sessions")
        .join(format!("{thread}.jsonl"));
    let contents = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, contents.replace("+after", "+later")).unwrap();
    let updated = summary(&sync(&fixture, thread, "turnLimit=1").await);
    assert_eq!(row["key"], updated["key"]);
    assert_eq!(row["fileSummary"], updated["fileSummary"]);
    assert_ne!(row["version"], updated["version"]);
    let stale = format!(
        "/api/sessions/{thread}/sync?host=local&{}",
        query(&row, 2, 0)
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &stale, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(
        sync(&fixture, thread, &query(&updated, 2, 0)).await["text"]
            .as_str()
            .unwrap()
            .contains("+later")
    );
    Arc::get_mut(&mut fixture.service)
        .unwrap()
        .history_scans
        .test_observer = Some(|_, _| Some("review".into()));
    let active = sync(&fixture, thread, "turnLimit=1").await;
    assert!(
        !active["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["role"] == "fileChanges")
    );
    let body = format!(
        "/api/sessions/{thread}/sync?host=local&{}",
        query(&updated, 0, 0)
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &body, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let start = cold["rows"][0]["key"].as_str().unwrap();
    let key = updated["key"].as_str().unwrap();
    let version = updated["version"].as_str().unwrap();
    let range = sync(
        &fixture,
        thread,
        &format!("mode=range&start={start}&end={key}&known={key}:{version}"),
    )
    .await;
    assert!(
        range["deleted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == key)
    );
}
