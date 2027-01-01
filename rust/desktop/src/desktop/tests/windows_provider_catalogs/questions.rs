//! A native edit can split persisted history while an earlier question stays open.
use super::*;
use std::{cell::Cell, sync::LazyLock};

static ASK: LazyLock<String> = LazyLock::new(|| {
    let item = json!({
        "type":"function_call", "id":"fc_fixture", "call_id":"call_question",
        "name":"request_user_input_async",
        "arguments":json!({"questions":[
            {"title":"Choose one", "options":["Alpha","Beta"]},
            {"title":"Choose another", "options":["Alpha","Beta"]}
        ]}).to_string()
    });
    let mut stream = String::new();
    for event in ["response.output_item.added", "response.output_item.done"] {
        let value = json!({"type":event,"output_index":0,"item":item});
        stream.push_str(&format!("data: {value}\n\n"));
    }
    let completed = json!({"type":"response.completed","response":{
        "id":"resp_question","object":"response","status":"completed","output":[item],
        "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}
    }});
    format!("{stream}data: {completed}\n\n")
});

async fn completed_page(owner: &mut OwnerSession, thread: Uuid, count: usize) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let page = owner
                .request(
                    "thread/turns/list",
                    json!({"threadId":thread,"sortDirection":"desc","itemsView":"notLoaded","limit":10}),
                )
                .await
                .map_err(|error| anyhow::anyhow!("read native turns: {error:?}"))?;
            let turns = page["data"].as_array().context("expected native turns")?;
            if turns.len() == count && turns.iter().all(|turn| turn["status"] == "completed") {
                return Ok(page);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .with_context(|| format!("expected {count} completed turns"))?
}

async fn exercise(home: &Path) -> Result<()> {
    let console = Console::new(Directory::open(home.join("bridge"))?, home.to_owned())?;
    let thread = seed_cli_project(&console, home).await?;
    let mut owner = console.codex_creator(Source::Cli).await?;
    console
        .action(
            "codexSessionResume",
            json!({"thread":thread,"activate":true}),
        )
        .await?;
    let questions = || console.action("codexSessionQuestions", json!({"thread":thread}));
    let send = |text: &str| {
        console.action(
            "codexSessionSend",
            json!({
                "thread":thread, "id":Uuid::new_v4(), "text":text
            }),
        )
    };
    ensure!(send("Ask").await?["status"] == "accepted");
    completed_page(&mut owner, thread, 1).await?;
    let original = questions().await?;
    let pending = &original["questions"][0];
    let question = &pending["params"]["questions"][0];
    ensure!(original["ownerVerified"] == true && question["question"] == "Choose one");
    ensure!(question["options"] == json!([{"label":"Alpha"},{"label":"Beta"}]));
    ensure!(send("Original").await?["status"] == "accepted");
    let before = completed_page(&mut owner, thread, 2).await?;
    ensure!(before["itemsRevision"].is_string());
    // Another client edits the last input. The attached desktop must re-read both pages.
    owner
        .request(
            "thread/revert",
            json!({"threadId":thread,"beforeTurnId":before["data"][0]["id"]}),
        )
        .await
        .map_err(|error| anyhow::anyhow!("native revert: {error:?}"))?;
    let edited = owner
        .request("turn/start", json!({
            "threadId":thread,"turnTrigger":"edit_user_message","clientUserMessageId":Uuid::new_v4(),
            "input":[{"type":"text","text":"Replacement","text_elements":[]}]
        }))
        .await
        .map_err(|error| anyhow::anyhow!("native replacement: {error:?}"))?;
    let after = completed_page(&mut owner, thread, 2).await?;
    ensure!(after["data"][0]["id"] == edited["turn"]["id"]);
    ensure!(after.get("itemsRevision") == Some(&Value::Null));
    ensure!(
        questions().await? == original,
        "edit changed the earlier question"
    );
    let skipped_id = question["id"].as_str().context("first question ID")?;
    let remaining = &pending["params"]["questions"][1];
    let id = remaining["id"].as_str().context("second question ID")?;
    let answer = json!({"thread":thread, "requestId":pending["id"], "answers":{(id):["Beta"]}});
    ensure!(
        console
            .action("codexSessionAnswer", answer.clone())
            .await
            .is_err()
    );
    let skip = json!({"thread":thread, "requestId":pending["id"], "questionId":skipped_id});
    let receipt = console
        .action("codexSessionSkipQuestion", skip.clone())
        .await?;
    ensure!(receipt["status"] == "skipped" && receipt["questionId"] == skipped_id);
    ensure!(
        console
            .action("codexSessionSkipQuestion", skip)
            .await
            .is_err()
    );
    ensure!(questions().await?["questions"][0]["params"]["questions"] == json!([remaining]));
    let mut stale = answer.clone();
    stale["answers"][skipped_id] = json!(["Alpha"]);
    ensure!(console.action("codexSessionAnswer", stale).await.is_err());
    let unchanged = completed_page(&mut owner, thread, 2).await?;
    ensure!(unchanged["data"][0]["id"] == edited["turn"]["id"]);
    let result = console.action("codexSessionAnswer", answer.clone()).await?;
    ensure!(result["status"] == "accepted", "answer: {result}");
    completed_page(&mut owner, thread, 3).await?;
    ensure!(questions().await?["questions"] == json!([]));
    let stale = console
        .action("codexSessionAnswer", answer)
        .await
        .err()
        .context("stale answer accepted")?;
    ensure!(stale.to_string().contains("已处理或已过期"));
    owner.connection.client.close().await;
    console.live_session(thread).await?.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a packaged Windows x64 Codex daemon and a short temporary directory"]
async fn isolated_question_survives_native_edit() -> Result<()> {
    let first = Cell::new(true);
    let (base, _requests) = serve_http_fixture(move |headers| {
        if !headers.starts_with("POST /v1/responses ") {
            return ("application/json", r#"{"data":[]}"#);
        }
        if first.replace(false) {
            return ("text/event-stream", ASK.as_str());
        }
        ("text/event-stream", continuation::COMPLETED)
    })
    .await?;
    let catalog = json!({"models":[{
        "slug":"gpt-5.4", "display_name":"Local model", "supported_reasoning_levels":[],
        "shell_type":"unified_exec", "visibility":"list", "supported_in_api":true,
        "priority":1, "base_instructions":"Isolated fixture.", "support_verbosity":false,
        "apply_patch_tool_type":"freeform", "truncation_policy":{"mode":"tokens","limit":10000},
        "experimental_supported_tools":["request_user_input_async"]
    }]});
    let fixture = Fixture::loopback(&base, Some(catalog))?;
    let checked = async {
        fixture.control("start")?;
        exercise(fixture.root.path()).await
    }
    .await;
    let stopped = fixture.control("stop");
    checked?;
    stopped
}
