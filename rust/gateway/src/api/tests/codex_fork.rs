use super::*;
use bridge_app::Library;
use std::io::Write;

#[tokio::test]
async fn fork_requires_a_current_local_join_and_accepts_only_the_workbench_request() {
    let mut fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let route = format!("/api/sessions/{thread}/message-action");
    let path = format!("{route}?host=local");
    let request = json!({"id":Uuid::new_v4(),"key":format!("sync.{}-0","1".repeat(24)),
        "action":"fork","text":null,"version":"2".repeat(24)});
    for (login, expected) in [
        (false, StatusCode::UNAUTHORIZED),
        (true, StatusCode::FORBIDDEN),
    ] {
        let (status, _, _) = raw_request(
            &fixture,
            Method::POST,
            &path,
            &[("origin", "http://127.0.0.1:18765")],
            login,
        )
        .await;
        assert_eq!(status, expected);
    }
    assert_eq!(
        api_request(&fixture, Method::GET, &path, Value::Null)
            .await
            .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    for query in [
        "host=wsl",
        "host=remote",
        "entry=cli",
        "host=local&host=local",
        "cwd=home",
    ] {
        assert_eq!(
            api_request(
                &fixture,
                Method::POST,
                &format!("{route}?{query}"),
                request.clone()
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    for key in [
        "turnId",
        "lastTurnId",
        "beforeTurnId",
        "input",
        "turnTrigger",
        "clientUserMessageId",
        "threadId",
        "modelProvider",
        "cwd",
        "sandbox",
        "threadSource",
        "attachToSource",
        "approvalPolicy",
    ] {
        let mut altered = request.clone();
        altered[key] = json!("override");
        assert_eq!(
            api_request(&fixture, Method::POST, &path, altered).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    for (key, value) in [
        ("action", "edit-fork"),
        ("version", "stale"),
        ("key", "sync.turn-id"),
    ] {
        let mut altered = request.clone();
        altered[key] = json!(value);
        assert_eq!(
            api_request(&fixture, Method::POST, &path, altered).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        api_request(&fixture, Method::POST, &path, request.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(fixture.service.live_sessions.read().await.is_empty());
    for action in ["edit", "edit-fork"] {
        let mut edit = request.clone();
        edit["action"] = json!(action);
        for invalid in [
            Value::Null,
            json!("  "),
            json!({"text":"raw"}),
            json!("a".repeat(100_001)),
        ] {
            edit["text"] = invalid;
            assert_eq!(
                api_request(&fixture, Method::POST, &path, edit.clone())
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        edit["text"] = json!("文".repeat(100_000));
        assert_eq!(
            api_request(&fixture, Method::POST, &path, edit.clone())
                .await
                .0,
            StatusCode::CONFLICT
        );
        edit["text"] = json!("a".repeat(crate::api::codex_fork::MAX_REQUEST_BYTES));
        assert_eq!(
            api_request(&fixture, Method::POST, &path, edit).await.0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }
    assert!(fixture.service.live_sessions.read().await.is_empty());
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    assert_eq!(
        api_request(&fixture, Method::POST, &path, request).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn fork_history_uses_only_verified_prefixes_and_binds_detail_to_the_child()
-> anyhow::Result<()> {
    let fixture = api_fixture(None);
    let parent = Uuid::new_v4();
    let child = Uuid::new_v4();
    let grandchild = Uuid::new_v4();
    seed_codex_history(&fixture, parent);
    let service = &fixture.service;
    let home = &service.profile.codex_home;
    let path = |thread| home.join("sessions").join(format!("{thread}.jsonl"));
    let mut original = std::fs::File::create(path(parent))?;
    writeln!(
        original,
        "{}",
        json!({"type":"session_meta","ordinal":0,"payload":{"id":parent,"history_mode":"paginated"}})
    )?;
    let write_turn = |file: &mut std::fs::File,
                      n: u32,
                      turn: &str,
                      text: &str|
     -> anyhow::Result<()> {
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","ordinal":n,"payload":{"type":"task_started","turn_id":turn}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","ordinal":n+1,"payload":{"type":"message","role":"assistant","id":format!("msg-{turn}"),"phase":"final_answer","content":[{"type":"output_text","text":text}]}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","ordinal":n+2,"payload":{"type":"task_complete","turn_id":turn}})
        )?;
        Ok(())
    };
    let answer = "界".repeat(7600);
    write_turn(&mut original, 1, "cut", &answer)?;
    let boundary = original.metadata()?.len();
    write_turn(&mut original, 4, "excluded", "outside branch")?;
    let db = rusqlite::Connection::open(home.join("state_fixture.sqlite"))?;
    let branch = |id: Uuid, base: Uuid, n: u32, end: u64| -> anyhow::Result<std::fs::File> {
        let mut file = std::fs::File::create(path(id))?;
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","ordinal":n,"payload":{"id":id,"history_mode":"paginated","forked_from_id":base,"forked_from_ordinal_exclusive":n,
            "history_base":{"thread_id":base,"end_ordinal_exclusive":n,"end_byte_offset":end}}})
        )?;
        db.execute("INSERT OR REPLACE INTO threads SELECT ?1,cwd,archived,?2,updated_at,title,source,model_provider FROM threads WHERE id=?3",rusqlite::params![id.to_string(),path(id).to_str(),parent.to_string()])?;
        Ok(file)
    };
    let mut second = branch(child, parent, 4, boundary)?;
    write_turn(&mut second, 5, "next", "new reply")?;
    let next_boundary = second.metadata()?.len();
    write_turn(&mut second, 8, "excluded-2", "outside nested branch")?;
    branch(grandchild, child, 8, next_boundary)?;
    let history = service.codex.history(grandchild, 10).await?;
    assert_eq!(
        history
            .turns
            .iter()
            .map(|turn| turn.id.as_str())
            .collect::<Vec<_>>(),
        ["cut", "next"]
    );
    let route = format!("/api/sessions/{grandchild}/sync?host=local&mode=recent");
    let (status, data) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let rows = data["index"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["turnId"], "cut");
    assert_eq!(rows[1]["turnId"], "next");
    assert!(rows[0].get("forkable").is_none());
    assert_eq!(data["meta"]["access"]["canEditMessages"], false);
    let owner = service.codex.provenance(grandchild).await?;
    let key = rows[0]["key"].as_str().unwrap();
    let version = rows[0]["version"].as_str().unwrap();
    let cut = super::super::history_sync::fork_point(service, &owner, key, version)
        .await
        .unwrap();
    assert_eq!(cut.turn(), "cut");
    assert!(
        super::super::history_sync::fork_point(service, &owner, key, "stale")
            .await
            .is_err()
    );
    let mut before = None;
    let mut selected = vec![];
    for _ in 0..4 {
        let page = service.codex.history_page(grandchild, before, 1).await?;
        assert!(!page.reset);
        selected.extend(page.rows);
        before = page.before;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(selected.len(), 2);
    let row = &selected[1];
    let detail = |id| {
        service
            .codex
            .sync_body(id, row.cursor.clone(), row.version.clone(), 7597)
    };
    assert_eq!(detail(grandchild).await?.text, "界界界");
    assert!(detail(child).await.is_err());
    assert!(detail(parent).await.is_err());
    branch(child, parent, 4, boundary - 1)?;
    assert!(detail(grandchild).await.is_err());
    assert!(service.codex.history_page(child, None, 2).await.is_err());
    branch(child, parent, 4, original.metadata()?.len())?;
    assert!(service.codex.history_page(child, None, 2).await.is_err());
    branch(child, child, 4, boundary)?;
    assert!(service.codex.history_page(child, None, 2).await.is_err());
    Ok(())
}

#[tokio::test]
async fn edited_history_binds_each_revision_and_discards_replaced_tails() -> anyhow::Result<()> {
    let fixture = api_fixture(None);
    let thread = Uuid::new_v4();
    let revision = Uuid::new_v4();
    let latest = Uuid::new_v4();
    seed_codex_history(&fixture, thread);
    let service = &fixture.service;
    let home = &service.profile.codex_home;
    let sessions = home.join("sessions");
    let original = sessions.join(format!("rollout-2026-12-31T10-10-01-{thread}.jsonl"));
    let previous = sessions.join(format!(
        "rollout-2026-12-31T10-10-05-{thread}_{revision}.jsonl"
    ));
    let current = sessions.join(format!(
        "rollout-2026-12-31T10-10-07-{thread}_{latest}.jsonl"
    ));
    let write_segment = |path: &std::path::Path,
                         n: u32,
                         base: Value,
                         turn: &str|
     -> anyhow::Result<u64> {
        let mut file = std::fs::File::create(path)?;
        let mut push = |ordinal, kind: &str, payload: Value| {
            writeln!(
                file,
                "{}",
                json!({"type":kind,"ordinal":ordinal,"payload":payload})
            )
        };
        push(
            n,
            "session_meta",
            json!({"id":thread,"history_mode":"paginated","history_base":base,"model_provider":"openai"}),
        )?;
        push(
            n + 1,
            "event_msg",
            json!({"type":"task_started","turn_id":turn}),
        )?;
        push(
            n + 2,
            "response_item",
            json!({"type":"message","role":"user","content":[{"type":"input_text","text":"system context"}],
            "internal_chat_message_metadata_passthrough":{"content_item_kinds":["environments.environment_context"]}}),
        )?;
        push(
            n + 3,
            "response_item",
            json!({"type":"message","role":"user","id":format!("msg_{turn}"),
            "content":[{"type":"input_text","text":turn}],"internal_chat_message_metadata_passthrough":{
                "turn_id":turn,"content_item_kinds":["user.text"],"content_item_metadata":[{"provenance":{"type":"user"}}]}}),
        )?;
        push(
            n + 4,
            "event_msg",
            json!({"type":"task_complete","turn_id":turn}),
        )?;
        let end = file.metadata()?.len();
        if path != current {
            writeln!(
                file,
                "{}",
                json!({"ordinal":n+5,"type":"response_item","payload":{"type":"message","role":"assistant","content":"discarded"}})
            )?;
        }
        Ok(end)
    };
    let first = write_segment(&original, 0, Value::Null, "first")?;
    let second = write_segment(
        &previous,
        5,
        json!({"thread_id":thread,"end_ordinal_exclusive":5,"end_byte_offset":first}),
        "second",
    )?;
    let base = json!({"thread_id":revision,"end_ordinal_exclusive":10,"end_byte_offset":second});
    write_segment(&current, 10, base, "third")?;
    let db = rusqlite::Connection::open(home.join("state_fixture.sqlite"))?;
    let route = format!("/api/sessions/{thread}/sync?host=local&mode=recent");
    let (status, initial) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    db.execute(
        "UPDATE threads SET rollout_path=?1 WHERE id=?2",
        rusqlite::params![current.to_str(), thread.to_string()],
    )?;
    let (status, data) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let generation = &data["meta"]["historyGeneration"];
    assert!(generation.is_string());
    assert_ne!(generation, &initial["meta"]["historyGeneration"]);
    assert!(!data.to_string().contains(&latest.to_string()));
    let rows = data["index"].as_array().unwrap();
    assert!(rows.iter().all(|row| row.get("editable").is_none()));
    assert_eq!(
        rows.iter()
            .map(|row| row["turnId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    let owner = service.codex.provenance(thread).await?;
    let point = super::super::history_sync::fork_point(
        service,
        &owner,
        rows[1]["key"].as_str().unwrap(),
        rows[1]["version"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert!(point.is_input());
    assert_eq!(point.turn(), "second");
    let page = service.codex.history_page(thread, None, 10).await?;
    let previous_page = service.codex.history_page(thread, page.before, 10).await?;
    assert_eq!(page.rollout_id, Some(latest));
    assert_eq!(previous_page.rollout_id, page.rollout_id);
    let row = &previous_page.rows[0];
    let detail = || {
        service
            .codex
            .sync_body(thread, row.cursor.clone(), row.version.clone(), 0)
    };
    assert_eq!(detail().await?.text, "second");
    let duplicate = sessions.join(format!(
        "rollout-2026-12-31T10-10-06-{thread}_{revision}.jsonl"
    ));
    std::fs::copy(&previous, &duplicate)?;
    assert!(detail().await.is_err());
    std::fs::remove_file(duplicate)?;
    write_segment(
        &current,
        10,
        json!({"thread_id":latest,"end_ordinal_exclusive":10,"end_byte_offset":second}),
        "third",
    )?;
    assert!(service.codex.history_page(thread, None, 10).await.is_err());
    Ok(())
}
