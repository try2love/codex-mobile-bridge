use super::*;
use bridge_providers::claude_desktop::{Connector, PREFIX};
use std::{
    io::Write,
    process::{Child, Command, Stdio},
};
use uuid::Uuid;

fn detail(id: &str, before: Option<String>) -> Read {
    Read::Detail {
        id: id.to_string(),
        before,
        limit: 2,
    }
}

fn connector(cwd: &Path, home: &Path, mode: &str, script: &str) -> Result<Child> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/claude-desktop-mailbox.cjs");
    let mut child = Command::new("node")
        .arg(fixture)
        .arg(cwd)
        .arg(home)
        .arg(mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    child.stdin.take().unwrap().write_all(script.as_bytes())?;
    Ok(child)
}

#[test]
fn original_connector_signs_direct_and_trusted_empty_folder_history() -> Result<()> {
    for mode in ["direct", "staged"] {
        let temp = tempfile::tempdir()?;
        let root = Directory::open(temp.path().join("中文 资料"))?;
        let home = temp.path().join("profile");
        fs::create_dir(&home)?;
        let cwd = workspace(&root)?;
        let (mut slot, script) = mailbox::Mailbox::prepare(cwd.clone(), &home, Arc::default())?;
        ensure!(
            script.lines().count() <= 16
                && script
                    .lines()
                    .all(|line| line.encode_utf16().count() <= 3500)
        );
        let mut child = connector(&cwd, &home, mode, &script)?;
        let result = (|| -> Result<()> {
            slot.handshake()?;
            let mut history = Library::default();
            ensure!(slot.call("code", "sendMessage", json!([])).is_err());
            let list = history.read(&mut slot, Read::List)?;
            ensure!(list["complete"] == true && list["sessions"].as_array().unwrap().len() == 2);
            ensure!(!list.to_string().contains("PRIVATE_INPUT"));
            let code = list["sessions"][0]["id"].as_str().unwrap();
            let cowork = list["sessions"][1]["id"].as_str().unwrap();
            ensure!(
                code != cowork
                    && code.starts_with(PREFIX)
                    && list["sessions"][1]["archived"] == true
            );
            ensure!(
                Library::default()
                    .read(&mut slot, detail(code, None))
                    .is_err()
            );
            let page = history.read(&mut slot, detail(code, None))?;
            ensure!(
                page["messages"][1]["text"] == "原版回复"
                    && page["contextUsage"]["usedTokens"] == 12
            );
            ensure!(page["readOnly"] == true && page["capabilities"]["send"] == false);
            let before = page["history"]["before"].as_str().unwrap().to_owned();
            ensure!(
                history
                    .read(&mut slot, detail(cowork, Some(before.clone())))
                    .is_err()
            );
            ensure!(history.read(&mut slot, detail(cowork, None)).is_err());
            let older = history.read(&mut slot, detail(code, Some(before)))?;
            ensure!(
                older["messages"][0]["text"] == "较早记录" && older["history"]["hasMore"] == false
            );
            let catalog = history.read(&mut slot, Read::OfficialModels)?;
            ensure!(catalog["groups"][0]["models"][0]["id"] == "claude-fixture");
            ensure!(!catalog.to_string().contains("PRIVATE_MODEL"));
            slot.stop()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result.with_context(|| format!("{mode} connector exited with {status}"))?;
        ensure!(status.success(), "{mode} connector exited with {status}");
        ensure!(cwd.join("staged-ack.json").exists() == (mode == "staged"));
        ensure!(cwd.join("response.json").exists() == (mode == "direct"));
        let request: Value = serde_json::from_slice(&fs::read(cwd.join("request.json"))?)?;
        let value: Value = serde_json::from_str(request["payload"].as_str().unwrap())?;
        ensure!(value["type"] == "stop" && value["seq"] == 6);
    }
    Ok(())
}

#[tokio::test]
async fn original_connector_only_submits_explicit_owner_bound_actions_once() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = Directory::open(temp.path().join("bridge"))?;
    let home = temp.path().join("profile");
    fs::create_dir(&home)?;
    let cwd = workspace(&root)?;
    let console = Console::new(root, temp.path().join("codex"))?;
    let flags = Arc::new(Flags::default());
    let (mut slot, script) = mailbox::Mailbox::prepare(cwd.clone(), &home, flags.clone())?;
    slot.account_kind = Some("api");
    let mut child = connector(&cwd, &home, "control", &script)?;
    slot.handshake()?;
    let (sender, receiver) = mpsc::sync_channel(4);
    flags.connected.store(true, Ordering::Release);
    let running = flags.clone();
    let task = spawn_blocking(move || serve(|| Ok(()), slot, receiver, &running));
    *console.claude_desktop.0.lock().unwrap() = State {
        enabled: true,
        worker: Some(Worker {
            flags,
            sender,
            task,
        }),
    };
    let result = exercise_controls(&console, &cwd).await;
    console.claude_desktop.shutdown().await;
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(status.success());
    Ok(())
}

async fn exercise_controls(console: &Console, cwd: &Path) -> Result<()> {
    let mutations = cwd.join("mutations.json");
    let list = console
        .action("claudeSessions", json!({"desktop":true}))
        .await?;
    let id = &list["sessions"][0]["id"];
    let page = console
        .action("claudeHistory", json!({"id":id,"limit":2}))
        .await?;
    ensure!(
        page["readOnly"] == true
            && page["capabilities"]["send"] == false
            && page["capabilities"]["resume"] == true
    );
    let resume = json!({"id":id,"operationId":Uuid::new_v4(),"profileIdentity":page["profileIdentity"],"sessionGuard":page["sessionGuard"]});
    let mut invalid = resume.clone();
    invalid["profileIdentity"] = json!("1".repeat(64));
    ensure!(
        console
            .action("claudeSessionResume", invalid)
            .await
            .is_err()
    );
    let owner = console
        .action("claudeSessionResume", resume.clone())
        .await?;
    ensure!(owner["status"] == "ready" && owner["state"]["capabilities"]["send"] == true);
    ensure!(!mutations.exists());
    ensure!(page["capabilities"]["archive"] == true && page["capabilities"]["fork"] == true);
    ensure!(page["messages"][0].get("forkMessageId").is_none());
    let fork_id = Uuid::new_v4();
    let mut fork = json!({"id":id,"operationId":fork_id,"ownerGeneration":owner["ownerGeneration"],
        "sessionGuard":page["sessionGuard"],"messageId":page["messages"][1]["forkMessageId"]});
    let mut forged = fork.clone();
    forged["messageId"] = json!(Uuid::new_v4());
    ensure!(console.action("claudeSessionFork", forged).await.is_err());
    let child = console.action("claudeSessionFork", fork.clone()).await?;
    ensure!(child["status"] == "ready" && child["id"] != *id && child["replayed"] == false);
    ensure!(console.action("claudeSessionFork", fork.clone()).await?["replayed"] == true);
    fork["messageId"] = json!(Uuid::new_v4());
    ensure!(console.action("claudeSessionFork", fork).await.is_err());
    let mut archive = resume.clone();
    archive["operationId"] = json!(Uuid::new_v4());
    archive["archived"] = json!(true);
    let mut wrong = archive.clone();
    wrong["id"] = list["sessions"][2]["id"].clone();
    ensure!(list["sessions"][2]["backend"] == "cowork");
    ensure!(console.action("claudeSessionArchive", wrong).await.is_err());
    for replayed in [false, true] {
        let result = console
            .action("claudeSessionArchive", archive.clone())
            .await?;
        ensure!(result["status"] == "confirmed" && result["replayed"] == replayed);
    }
    let archived = console
        .action("claudeHistory", json!({"id":id,"limit":2}))
        .await?;
    ensure!(
        archived["capabilities"]["unarchive"] == true && archived["capabilities"]["resume"] != true
    );
    archive["operationId"] = json!(Uuid::new_v4());
    archive["archived"] = json!(false);
    archive["sessionGuard"] = archived["sessionGuard"].clone();
    archive["disconnect"] = json!(true);
    ensure!(
        console
            .action("claudeSessionArchive", archive.clone())
            .await
            .is_err()
    );
    archive["disconnect"] = json!(false);
    ensure!(console.action("claudeSessionArchive", archive).await?["status"] == "confirmed");
    let expired = json!({"id":id,"ownerGeneration":owner["ownerGeneration"]});
    ensure!(
        console
            .action("claudeSessionStatus", expired)
            .await
            .is_err()
    );
    let owner = console.action("claudeSessionResume", resume).await?;
    let generation = &owner["ownerGeneration"];
    let identity = json!({"id":id,"ownerGeneration":generation});
    let mut rename = json!({"id":id,"ownerGeneration":generation,"operationId":Uuid::new_v4(),
        "title":"新标题","sessionGuard":page["sessionGuard"]});
    let mut create = json!({"id":id,"profileIdentity":page["profileIdentity"],"sessionGuard":page["sessionGuard"],
        "operationId":Uuid::new_v4(),"text":"首条消息"});
    create["cwd"] = json!("C:/other");
    ensure!(
        console
            .action("claudeSessionCreate", create.clone())
            .await
            .is_err()
    );
    create.as_object_mut().unwrap().remove("cwd");
    let created = console
        .action("claudeSessionCreate", create.clone())
        .await?;
    ensure!(created["status"] == "ready" && created["id"] != *id && created["replayed"] == false);
    let again = console
        .action("claudeSessionCreate", create.clone())
        .await?;
    ensure!(again["replayed"] == true && again["id"] == created["id"]);
    create["text"] = json!("替换首条消息");
    ensure!(console.action("claudeSessionCreate", create).await.is_err());
    for replayed in [false, true] {
        let reply = console
            .action("claudeSessionRename", rename.clone())
            .await?;
        ensure!(
            reply["status"] == "confirmed"
                && reply["replayed"] == replayed
                && reply["result"]["id"] == *id
        );
    }
    rename["title"] = json!("another");
    ensure!(console.action("claudeSessionRename", rename).await.is_err());
    let operation = || json!({"id":id,"ownerGeneration":generation,"operationId":Uuid::new_v4()});
    let models = console.action("claudeSessionModels", operation()).await?;
    ensure!(!models.to_string().contains("PRIVATE_MODEL"));
    let mut settings = operation();
    settings["selection"] = json!({"model":"claude-fixture","effort":"high","modelCatalogIdentity":models["cache"]["identity"]});
    ensure!(console.action("claudeSessionSettings", settings).await?["status"] == "accepted");
    let status = console
        .action("claudeSessionStatus", identity.clone())
        .await?;
    let mut compact = operation();
    compact["sessionGuard"] = page["sessionGuard"].clone();
    ensure!(
        console
            .action("claudeSessionCompact", compact.clone())
            .await
            .is_err()
    );
    compact["operationId"] = json!(Uuid::new_v4());
    compact["sessionGuard"] = status["sessionGuard"].clone();
    ensure!(
        console
            .action("claudeSessionCompact", compact.clone())
            .await?["status"]
            == "accepted"
    );
    let mut send = operation();
    send["text"] = json!("question");
    for (key, wrong) in [
        ("ownerGeneration", json!(Uuid::new_v4())),
        ("target", json!("remote")),
        ("action", json!("stop")),
        ("method", json!("start")),
        ("text", json!("/compact")),
    ] {
        let mut bad = send.clone();
        bad["operationId"] = json!(Uuid::new_v4());
        bad[key] = wrong;
        ensure!(console.action("claudeSessionSend", bad).await.is_err());
    }
    for replayed in [false, true] {
        let reply = console.action("claudeSessionSend", send.clone()).await?;
        ensure!(reply["status"] == "accepted" && reply["replayed"] == replayed);
    }
    let pending = console
        .action("claudeSessionApprovals", identity.clone())
        .await?;
    ensure!(!pending.to_string().contains("native-id"));
    let mut respond = operation();
    respond["response"] = json!({"requestId":pending["requests"][0]["id"],"decision":"accept",
        "answers":{"choice":{"answers":["继续"]}}});
    ensure!(
        console
            .action("claudeSessionRespond", respond.clone())
            .await?["status"]
            == "accepted"
    );
    respond["operationId"] = json!(Uuid::new_v4());
    ensure!(
        console
            .action("claudeSessionRespond", respond)
            .await
            .is_err()
    );
    ensure!(console.action("claudeSessionStop", operation()).await?["status"] == "accepted");
    let mut lost = operation();
    lost["text"] = json!("uncertain");
    for replayed in [false, true] {
        let reply = console.action("claudeSessionSend", lost.clone()).await?;
        ensure!(reply["status"] == "unknown" && reply["replayed"] == replayed);
    }
    let log: Value = serde_json::from_slice(&fs::read(mutations)?)?;
    assert_eq!(
        log,
        json!([
            ["fork", format!("local_{fork_id}"), "reply"],
            ["archive", false],
            ["unarchive"],
            ["create", "首条消息"],
            ["rename", "新标题"],
            ["model", "claude-fixture"],
            ["effort", "high"],
            ["send", "/compact", compact["operationId"]],
            ["send", "question", send["operationId"]],
            ["respond", "once"],
            ["interrupt"],
            ["send", "uncertain", lost["operationId"]]
        ])
    );
    Ok(())
}

#[tokio::test]
async fn frontend_cannot_supply_the_owner_profile_or_program() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("bridge"))?;
    let console = Console::new(directory.clone(), root.path().join("codex"))?;
    for value in [
        json!({"action":"connect-claude","pid":42}),
        json!({"action":"connect-claude","script":"outside"}),
        json!({"action":"connect-claude"}),
        json!({"action":"toggle-client","provider":"claude","enabled":false,"quitDesktop":true}),
        json!({"action":"claude-prerequisites","workspace":"other"}),
    ] {
        ensure!(console.action("desktopSessions", value).await.is_err());
    }
    ensure!(
        console
            .action("claudeSessions", json!({"desktop":true}))
            .await
            .is_err()
    );
    ensure!(
        console
            .action(
                "claudeHistory",
                json!({"id":format!("{PREFIX}{}",Uuid::new_v4())})
            )
            .await
            .is_err()
    );
    ensure!(!directory.root().join("claude-desktop").exists());
    let status = console
        .action("desktopSessions", json!({"action":"status"}))
        .await?;
    ensure!(
        status["gatewayRunning"] == false && status["backends"]["claude"]["connected"] == false
    );
    Ok(())
}
