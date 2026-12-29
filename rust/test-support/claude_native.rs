//! Native CLI, disposable user profile and loopback-only Messages API.
use super::*;
use std::{env, fs, net::Ipv4Addr};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::Command,
    time::{sleep, timeout},
};

const MODEL: &str = "claude-sonnet-4-5-20250929";

#[tokio::test]
#[ignore = "requires an installed Claude Code CLI with stream-json and session registration"]
async fn isolated_claude_creation_and_resume() -> Result<()> {
    let name = "CMB_CLAUDE_ISOLATED_ROOT";
    if let Some(root) = env::var_os(name) {
        let root = PathBuf::from(root);
        ensure!(root == env::current_dir()? && env::var("ANTHROPIC_API_KEY")? == "fixture-only");
        ensure!(ClaudeCliStore::from_environment().profile_dir() == root.join("profile"));
        let url = env::var("ANTHROPIC_BASE_URL")?;
        ensure!(
            url.strip_prefix("http://127.0.0.1:")
                .is_some_and(|port| port.parse::<u16>().is_ok())
        );
        return exercise(&root).await;
    }

    // Isolate environment changes from concurrent tests and from all live accounts.
    let root = tempfile::Builder::new().prefix("cmb-claude-").tempdir()?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(serve_messages(listener));
    let mut command = Command::new(env::current_exe()?);
    command
        .current_dir(root.path())
        .env_clear()
        .args([
            "--exact",
            "desktop::tests::claude_native::isolated_claude_creation_and_resume",
            "--ignored",
            "--nocapture",
        ])
        .env(name, root.path())
        .env("CLAUDE_CONFIG_DIR", root.path().join("profile"))
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_AUTOUPDATER", "1")
        .env("ANTHROPIC_API_KEY", "fixture-only")
        .env("ANTHROPIC_BASE_URL", url)
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .kill_on_drop(true);
    for var in [
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        command.env(var, root.path());
    }
    for var in [
        "PATH",
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "ProgramFiles",
        "LD_LIBRARY_PATH",
    ] {
        if let Some(value) = env::var_os(var) {
            command.env(var, value);
        }
    }
    let status = timeout(Duration::from_secs(110), command.status()).await??;
    ensure!(status.success(), "isolated Claude test failed");
    ensure!(timeout(Duration::from_secs(3), server).await??? == 5);
    Ok(())
}

async fn serve_messages(listener: TcpListener) -> Result<usize> {
    let mut calls = 0;
    while calls < 5 {
        let (stream, _) = listener.accept().await?;
        let mut input = BufReader::new(stream.take(2 * 1024 * 1024));
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            ensure!(input.read_line(&mut headers).await? > 0 && headers.len() < 65_536);
        }
        ensure!(
            headers
                .split_whitespace()
                .nth(1)
                .and_then(|url| url.split('?').next())
                == Some("/v1/messages")
        );
        ensure!(
            headers
                .lines()
                .any(|line| line.eq_ignore_ascii_case("x-api-key: fixture-only"))
        );
        let length = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
            .context("no body length")?
            .1
            .trim()
            .parse::<usize>()?;
        ensure!(length < 2 * 1024 * 1024);
        let mut body = vec![0; length];
        input.read_exact(&mut body).await?;
        let request: Value = serde_json::from_slice(&body)?;
        ensure!(request["stream"] == true && request["model"] == MODEL);
        ensure!(!body.windows(13).any(|bytes| bytes == b"must not send"));
        calls += 1;
        if calls == 4 {
            let result = request["messages"]
                .as_array()
                .and_then(|messages| messages.last())
                .context("missing tool result")?;
            ensure!(
                result["role"] == "user"
                    && result["content"]
                        .as_array()
                        .is_some_and(|parts| parts.iter().any(|part| {
                            part["type"] == "tool_result"
                                && part["tool_use_id"] == "toolu_fixture_choice"
                                && part["is_error"] != true
                                && part["content"].to_string().contains("Fixture blue")
                        })),
                "native Claude did not apply the selected answer"
            );
        }
        let (block, delta, stop) = if calls == 5 {
            let prompt = request["messages"]
                .as_array()
                .and_then(|items| items.last())
                .context("missing summary request")?
                .to_string();
            ensure!(prompt.contains("summary") && !prompt.contains("/compact"));
            (
                json!({"type":"text","text":""}),
                json!({"type":"text_delta","text":"<summary>Local fixture summary</summary>"}),
                "end_turn",
            )
        } else if calls == 3 {
            let input = json!({"questions":[{"question":"Pick one", "header":"Fixture", "multiSelect":false,
                "options":[{"label":"Fixture blue","description":"First"},{"label":"Fixture red","description":"Second"}]}]});
            (
                json!({"type":"tool_use","id":"toolu_fixture_choice","name":"AskUserQuestion","input":{}}),
                json!({"type":"input_json_delta","partial_json":input.to_string()}),
                "tool_use",
            )
        } else {
            (
                json!({"type":"text","text":""}),
                json!({"type":"text_delta","text":format!("local reply {calls}")}),
                "end_turn",
            )
        };
        let usage = json!({"input_tokens":12,"output_tokens":3});
        let frames = [
            json!({"type":"message_start","message":{"id":format!("msg_fixture_{calls}"),"type":"message",
                "role":"assistant","content":[],"model":request["model"],"stop_reason":null,"stop_sequence":null,"usage":usage}}),
            json!({"type":"content_block_start","index":0,"content_block":block}),
            json!({"type":"content_block_delta","index":0,"delta":delta}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":null},"usage":usage}),
            json!({"type":"message_stop"}),
        ];
        let mut output = input.into_inner().into_inner();
        output
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await?;
        for frame in frames {
            let event = frame["type"].as_str().unwrap();
            output
                .write_all(format!("event: {event}\ndata: {frame}\n\n").as_bytes())
                .await?;
        }
        output.shutdown().await?;
    }
    Ok(calls)
}

async fn history_after_reply(console: &Console, id: &str, expected: usize) -> Result<Value> {
    timeout(Duration::from_secs(25), async {
        loop {
            let owner = console.claude_live_sessions.read().await[id].clone();
            let status = owner.runtime.lock().await.status();
            ensure!(
                !matches!(
                    status,
                    ClaudeRuntimeStatus::Exited | ClaudeRuntimeStatus::Failed
                ),
                "CLI exited before reply"
            );
            if status == ClaudeRuntimeStatus::Idle {
                let history = console.action("claudeHistory", json!({"id":id})).await?;
                let messages = history["messages"].as_array().context("history missing")?;
                if messages
                    .iter()
                    .any(|row| row["text"] == format!("local reply {expected}"))
                {
                    ensure!(
                        messages.iter().filter(|row| row["role"] == "user").count() == expected
                    );
                    return Ok(history);
                }
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("Claude did not persist the expected reply")?
}

async fn exercise(root: &Path) -> Result<()> {
    let project = root.join("project with spaces");
    fs::create_dir(&project)?;
    fs::create_dir(root.join("profile"))?;
    fs::write(
        root.join("profile/settings.json"),
        r#"{"model":"fixture-not-selected","permissions":{"defaultMode":"plan"}}"#,
    )?;
    let open = || Console::new(Directory::open(root.join("bridge"))?, root.join("codex"));
    let console = open()?;
    let operation = Uuid::new_v4();
    let id = format!("claude:local:{operation}");
    let query = json!({"cwd":project});
    let catalog = console
        .action("claudeSessionCreationModels", query.clone())
        .await?;
    ensure!(catalog["models"] == json!([]) && catalog["capabilities"]["manualModels"] == true);
    let input = json!({"operationId":operation,"cwd":project,"text":"first fixture message",
        "model":MODEL,"manualModel":true,"modelCatalogIdentity":catalog["cache"]["identity"]});
    let mut stale = input.clone();
    stale["modelCatalogIdentity"] = json!("stale");
    ensure!(console.action("claudeSessionCreate", stale).await.is_err());
    let mut unsupported = input.clone();
    unsupported["operationId"] = json!(Uuid::new_v4());
    unsupported["text"] = json!("must not send");
    unsupported["manualEffort"] = json!(true);
    unsupported["effort"] = json!("low");
    let error = console
        .action("claudeSessionCreate", unsupported)
        .await
        .unwrap_err();
    ensure!(
        error.to_string().contains("思考强度"),
        "unexpected rejection: {error}"
    );
    ensure!(console.claude_live_sessions.read().await.is_empty());
    let (first, second) = tokio::try_join!(
        console.action("claudeSessionCreate", input.clone()),
        console.action("claudeSessionCreate", input.clone()),
    )?;
    let (created, replay) = if first["replayed"] == false {
        (first, second)
    } else {
        (second, first)
    };
    ensure!(
        created["status"] == "created" && created["replayed"] == false && created["id"] == id,
        "creation unconfirmed"
    );
    let history = history_after_reply(&console, &id, 1).await?;
    ensure!(history["session"]["model"] == MODEL && history["session"]["permissionMode"] == "plan");
    let cached = console.action("claudeSessionCreationModels", query).await?;
    ensure!(
        cached["models"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    let other = console
        .action("claudeSessionCreationModels", json!({"cwd":root}))
        .await?;
    ensure!(
        other["models"] == json!([]) && other["cache"]["identity"] != cached["cache"]["identity"]
    );
    ensure!(replay["replayed"] == true && replay["id"] == id);
    let mut changed = input.clone();
    changed["model"] = json!("other-model");
    ensure!(
        console
            .action("claudeSessionCreate", changed)
            .await
            .is_err()
    );
    let mut changed = input.clone();
    changed["text"] = json!("changed");
    ensure!(
        console
            .action("claudeSessionCreate", changed)
            .await
            .is_err()
    );
    let models = console
        .action(
            "claudeSessionModels",
            json!({"id":id,"operationId":Uuid::new_v4(),
        "ownerGeneration":created["ownerGeneration"]}),
        )
        .await?;
    ensure!(
        models["models"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    exercise_rename(&console, &id, &created["ownerGeneration"], "新建的会话").await?;
    exercise_settings(&console, &id, &created["ownerGeneration"], &models).await?;
    console.shutdown_handle().shutdown().await?;
    drop(console);
    let next = open()?;
    let replay = next.action("claudeSessionCreate", input).await?;
    ensure!(
        replay["replayed"] == true
            && replay["id"] == id
            && next.claude_live_sessions.read().await.is_empty()
    );
    let fresh = next.action("claudeHistory", json!({"id":id})).await?;
    ensure!(history["profileIdentity"] == fresh["profileIdentity"]);
    let resumed = next
        .action(
            "claudeSessionResume",
            json!({"id":id,"profileIdentity":fresh["profileIdentity"],
        "sessionGuard":fresh["sessionGuard"],"operationId":Uuid::new_v4()}),
        )
        .await?;
    ensure!(
        resumed["status"] == "ready" && resumed["ownerGeneration"] != created["ownerGeneration"]
    );
    exercise_rename(&next, &id, &resumed["ownerGeneration"], "恢复后的会话").await?;
    let send = json!({"id":id,"operationId":Uuid::new_v4(),"text":"second fixture message",
        "ownerGeneration":resumed["ownerGeneration"]});
    let accepted = next.action("claudeSessionSend", send.clone()).await?;
    ensure!(accepted["status"] == "accepted" && accepted["replayed"] == false);
    ensure!(next.action("claudeSessionSend", send).await?["replayed"] == true);
    history_after_reply(&next, &id, 2).await?;
    exercise_question(&next, &id, &resumed["ownerGeneration"]).await?;
    exercise_compact(&next, &id, &resumed["ownerGeneration"]).await?;
    next.shutdown_handle().shutdown().await?;
    Ok(())
}

async fn exercise_compact(console: &Console, id: &str, generation: &Value) -> Result<()> {
    let status = || {
        console.action(
            "claudeSessionStatus",
            json!({"id":id,"ownerGeneration":generation}),
        )
    };
    let before = status().await?;
    ensure!(before["canCompact"] == true && before["lastCompaction"].is_null());
    let visible = console.action("claudeHistory", json!({"id":id})).await?;
    ensure!(visible["session"]["contextUsage"]["usedTokens"] == 12);
    let action = "claudeSessionCompact";
    let request = json!({"id":id,"operationId":Uuid::new_v4(),"ownerGeneration":generation,"sessionGuard":before["sessionGuard"]});
    let mut stale = request.clone();
    stale["operationId"] = json!(Uuid::new_v4());
    stale["sessionGuard"] = json!("0".repeat(64));
    ensure!(console.action(action, stale).await?["status"] == "rejected");
    let mut forged = request.clone();
    forged["text"] = json!("/compact");
    ensure!(console.action(action, forged.clone()).await.is_err());
    forged.as_object_mut().unwrap().remove("sessionGuard");
    ensure!(console.action("claudeSessionSend", forged).await.is_err());
    let (first, second) = tokio::try_join!(
        console.action(action, request.clone()),
        console.action(action, request.clone())
    )?;
    ensure!(
        first["status"] == "accepted"
            && second["status"] == "accepted"
            && first["replayed"] != second["replayed"]
    );
    timeout(Duration::from_secs(20), async {
        loop {
            let current = status().await?;
            if current["state"] == "idle" {
                ensure!(
                    current["lastCompaction"]["operationId"] == request["operationId"],
                    "missing manual boundary: {current}"
                );
                ensure!(current["lastCompaction"]["preTokens"].is_u64());
                let saved = console.action("claudeHistory", json!({"id":id})).await?;
                if saved["session"]["contextUsage"].is_null()
                    && saved["sessionGuard"] != before["sessionGuard"]
                {
                    return Ok::<_, anyhow::Error>(());
                }
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await??;
    ensure!(console.action(action, request).await?["replayed"] == true);
    Ok(())
}

async fn exercise_rename(
    console: &Console,
    id: &str,
    generation: &Value,
    title: &str,
) -> Result<()> {
    let saved = console.action("claudeHistory", json!({"id":id})).await?;
    let rename = json!({"id":id,"operationId":Uuid::new_v4(),"title":title,
        "sessionGuard":saved["sessionGuard"],"ownerGeneration":generation});
    let mut wrong = rename.clone();
    wrong["ownerGeneration"] = json!(Uuid::new_v4());
    ensure!(console.action("claudeSessionRename", wrong).await.is_err());
    let mut stale = rename.clone();
    stale["operationId"] = json!(Uuid::new_v4());
    stale["sessionGuard"] = json!("f".repeat(64));
    ensure!(console.action("claudeSessionRename", stale).await?["status"] == "rejected");
    let result = console
        .action("claudeSessionRename", rename.clone())
        .await?;
    ensure!(
        result["status"] == "confirmed" && result["replayed"] == false,
        "rename {title}: {}",
        result["status"]
    );
    let replay = console
        .action("claudeSessionRename", rename.clone())
        .await?;
    ensure!(replay["status"] == "confirmed" && replay["replayed"] == true);
    let mut changed = rename;
    changed["title"] = json!("another title");
    ensure!(
        console
            .action("claudeSessionRename", changed)
            .await
            .is_err()
    );
    let after = console.action("claudeHistory", json!({"id":id})).await?;
    ensure!(after["session"]["title"] == title && saved["messages"] == after["messages"]);
    Ok(())
}

async fn exercise_settings(
    console: &Console,
    id: &str,
    generation: &Value,
    models: &Value,
) -> Result<()> {
    ensure!(models["currentModel"] == MODEL);
    let choice = models["models"]
        .as_array()
        .context("no models")?
        .iter()
        .find(|row| {
            row["id"].as_str().is_some_and(|id| id.contains("haiku"))
                && row["efforts"]
                    .as_array()
                    .is_some_and(|levels| levels.contains(&json!("high")))
        })
        .context("native Haiku option missing")?;
    let mut request = json!({"id":id,"ownerGeneration":generation,"operationId":Uuid::new_v4(),
        "selection":{"model":choice["id"],"effort":"high","modelCatalogIdentity":models["cache"]["identity"]}});
    let apply = |request| console.action("claudeSessionSettings", request);
    let (first, second) = tokio::try_join!(apply(request.clone()), apply(request.clone()))?;
    ensure!(
        first["status"] == "accepted"
            && second["status"] == "accepted"
            && first["replayed"] != second["replayed"],
        "model switch failed or repeated"
    );
    let read = || {
        console.action(
            "claudeSessionModels",
            json!({"id":id,"operationId":Uuid::new_v4(),"ownerGeneration":generation}),
        )
    };
    let current = read().await?;
    ensure!(current["currentModel"] == choice["id"] && current["currentEffort"] == "high");
    request["selection"]["effort"] = json!("auto");
    ensure!(apply(request.clone()).await.is_err());
    request["operationId"] = json!(Uuid::new_v4());
    ensure!(apply(request.clone()).await?["status"] == "rejected");
    request["operationId"] = json!(Uuid::new_v4());
    request["selection"]["modelCatalogIdentity"] = current["cache"]["identity"].clone();
    ensure!(apply(request).await?["status"] == "accepted");
    ensure!(read().await?["currentModel"] == choice["id"]);
    Ok(())
}

async fn exercise_question(console: &Console, id: &str, generation: &Value) -> Result<()> {
    let list = json!({"id":id,"ownerGeneration":generation});
    let action = "claudeSessionApprovals";
    let send = json!({"id":id,"operationId":Uuid::new_v4(),"text":"ask fixture question","ownerGeneration":generation});
    ensure!(console.action("claudeSessionSend", send).await?["status"] == "accepted");
    let owner = console.claude_live_sessions.read().await[id].clone();
    timeout(Duration::from_secs(20), async {
        loop {
            match owner.runtime.lock().await.status() {
                ClaudeRuntimeStatus::Running => (),
                ClaudeRuntimeStatus::ApprovalRequired => return Ok::<_, anyhow::Error>(()),
                status => bail!("unexpected status while waiting for question: {status:?}"),
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("missing native question")??;
    let requests = console.action(action, list.clone()).await?;
    let question = &requests["requests"][0];
    ensure!(question["needsInput"] == true && question["tool"] == "AskUserQuestion");
    let decide = "claudeSessionRespond";
    let mut reply = json!({"id":id,"ownerGeneration":generation,"operationId":Uuid::new_v4(),
        "response":{"requestId":question["id"],"decision":"accept","answers":{}}});
    ensure!(console.action(decide, reply.clone()).await?["status"] == "rejected");
    ensure!(console.action(action, list.clone()).await? == requests);
    reply["response"]["answers"] = json!({"Pick one":{"answers":["Fixture blue"]}});
    ensure!(console.action(decide, reply.clone()).await.is_err());
    reply["operationId"] = json!(Uuid::new_v4());
    let mut stale = reply.clone();
    stale["ownerGeneration"] = json!(Uuid::new_v4());
    ensure!(console.action(decide, stale).await.is_err());
    let (first, second) = tokio::try_join!(
        console.action(decide, reply.clone()),
        console.action(decide, reply.clone())
    )?;
    ensure!(
        first["status"] == "accepted"
            && second["status"] == "accepted"
            && first["replayed"] != second["replayed"]
    );
    reply["operationId"] = json!(Uuid::new_v4());
    ensure!(console.action(decide, reply).await?["status"] == "rejected");
    ensure!(console.action(action, list).await?["requests"] == json!([]));
    timeout(Duration::from_secs(20), async {
        while owner.runtime.lock().await.status() == ClaudeRuntimeStatus::Running {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    ensure!(owner.runtime.lock().await.status() == ClaudeRuntimeStatus::Idle);
    Ok(())
}
