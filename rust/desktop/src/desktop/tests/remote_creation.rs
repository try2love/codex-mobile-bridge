//! Opt-in test. Both transports must see the same disposable Linux CLI project.
use super::*;
use std::{env, fs};

fn remote_fixture(temp: &Path) -> Result<(Console, PathBuf, String, String)> {
    let root = env::var("CMB_TEST_CREATION_ROOT")?;
    let user = env::var("CMB_TEST_WSL_USER")?;
    let prefix = format!("/home/{user}/.cache/cmb-create.");
    ensure!(root.strip_prefix(&prefix).is_some_and(
        |suffix| suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    ));
    let source = PathBuf::from(env::var("CMB_TEST_WSL_HELPER")?);
    let helper = temp.join("resources/remote/bridge-remote-linux-x64");
    fs::create_dir_all(&helper)?;
    for name in ["bridge-remote", "bridge-remote.manifest.json"] {
        fs::copy(source.join(name), helper.join(name))?;
    }
    let local = temp.join("local");
    fs::create_dir(&local)?;
    let hosts = local.join(".codex-global-state.sqlite");
    let db = rusqlite::Connection::open(&hosts)?;
    db.execute_batch(
        "CREATE TABLE settings(scope TEXT, key TEXT, value TEXT, PRIMARY KEY(scope,key))",
    )?;
    db.execute(
        "INSERT INTO settings VALUES('global', 'codex-managed-remote-connections', ?1)",
        [json!([{"hostId":"ssh:fixture", "alias":"cmb-creation.invalid"}]).to_string()],
    )?;
    let directory = Directory::open(temp.join("settings"))?;
    let mut console = Console::new(directory, local)?;
    console.set_remote_access(RemoteAccess::for_executable(&temp.join("Bridge.exe")));
    Ok((console, hosts, root, user))
}

fn revoke_host(hosts: &Path) -> Result<()> {
    let db = rusqlite::Connection::open(hosts)?;
    let count = db.execute(
        "DELETE FROM settings WHERE scope='global' AND key='codex-managed-remote-connections'",
        [],
    )?;
    ensure!(count == 1);
    Ok(())
}

#[tokio::test]
#[ignore = "requires an isolated Claude profile shared by WSL and a pinned loopback OpenSSH alias"]
async fn packaged_claude_history_checks_the_registered_source() -> Result<()> {
    use bridge_domain::WslProvider;
    let temp = tempfile::tempdir()?;
    let (console, hosts, root, user) = remote_fixture(temp.path())?;
    let profile = bridge_storage::WslProfile::new(
        WslProvider::Claude,
        &env::var("CMB_TEST_WSL_DISTRO")?,
        &user,
        &format!("{root}/.claude"),
        "Isolated Claude",
    )?;
    let wsl = json!({"transport":"wsl", "hostId":profile.id});
    let ssh = json!({"transport":"ssh", "hostId":"ssh:fixture"});
    let list = |target: &Value| console.action("claudeSessions", json!({"target":target}));
    ensure!(list(&wsl).await.is_err());
    console
        .directory
        .add_wsl_profile(WslProvider::Claude, profile, None, || Ok(()))?;
    let mut previous = None;
    for target in [&wsl, &ssh] {
        let result = list(target).await?;
        let rows = result["sessions"].as_array().context("missing sessions")?;
        ensure!(result["readOnly"] == true && rows.len() == 1);
        let row = &rows[0];
        ensure!(row["host"] == target["hostId"] && row["runtime"] == target["transport"]);
        ensure!(row["access"]["readOnly"] == true && row["capabilities"]["resume"] == false);
        let mut page = json!({"target":target, "id":row["id"], "limit":1});
        let recent = console.action("claudeHistory", page.clone()).await?;
        ensure!(recent["messages"][0]["text"] == "second" && recent["readOnly"] == true);
        ensure!(recent.get("profileIdentity").is_none() && recent.get("sessionGuard").is_none());
        page["before"] = recent["history"]["before"].clone();
        let older = console.action("claudeHistory", page.clone()).await?;
        ensure!(older["messages"][0]["text"] == "first");
        if let Some((native, id, cursor)) = previous.take() {
            ensure!(row["nativeId"] == native && row["id"] != id);
            page["before"] = cursor;
            ensure!(console.action("claudeHistory", page.clone()).await.is_err());
            page["id"] = id;
            ensure!(console.action("claudeHistory", page).await.is_err());
        }
        previous = Some((
            row["nativeId"].clone(),
            row["id"].clone(),
            recent["history"]["before"].clone(),
        ));
    }
    revoke_host(&hosts)?;
    ensure!(list(&ssh).await.is_err());
    ensure!(console.claude_live_sessions.read().await.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "requires an isolated native Claude CLI, its loopback Messages fixture, WSL and pinned loopback SSH"]
async fn packaged_claude_control_is_bound_to_the_selected_host() -> Result<()> {
    use bridge_domain::WslProvider;
    let temp = tempfile::tempdir()?;
    let (console, hosts, root, user) = remote_fixture(temp.path())?;
    ensure!(env::var("CMB_TEST_CLAUDE_REMOTE").as_deref() == Ok("loopback-only"));
    let profile = bridge_storage::WslProfile::new(
        WslProvider::Claude,
        &env::var("CMB_TEST_WSL_DISTRO")?,
        &user,
        &format!("{root}/.claude"),
        "Isolated Claude",
    )?;
    let wsl = json!({"transport":"wsl", "hostId":profile.id});
    let ssh = json!({"transport":"ssh", "hostId":"ssh:fixture"});
    console
        .directory
        .add_wsl_profile(WslProvider::Claude, profile, None, || Ok(()))?;
    let mut previous = None;
    for target in [&wsl, &ssh] {
        let rows = console
            .action("claudeSessions", json!({"target":target}))
            .await?;
        ensure!(
            rows["readOnly"] == true
                && rows["sessions"]
                    .as_array()
                    .is_some_and(|rows| rows.len() == 1)
        );
        let row = &rows["sessions"][0];
        let id = row["id"].as_str().context("missing remote Claude id")?;
        let call = |command: Value| {
            console.action(
                "claudeRemoteSession",
                json!({"target":target, "id":id, "command":command}),
            )
        };
        if let Some(old) = previous.take() {
            ensure!(id != old);
            ensure!(
                console
                    .action(
                        "claudeRemoteSession",
                        json!({"target":target,"id":old,"command":{"action":"preview"}})
                    )
                    .await
                    .is_err()
            );
        }
        previous = Some(id.to_owned());
        ensure!(call(json!({"action":"preview","cwd":"/"})).await.is_err());
        let preview = call(json!({"action":"preview"})).await.context("preview")?;
        ensure!(preview["status"] == "preview" && preview.get("windowsDirectory").is_none());
        ensure!(!preview.to_string().contains("fixture-only"));
        let resume = json!({"action":"resume", "operationId":Uuid::new_v4(),
            "profileIdentity":preview["profileIdentity"], "sessionGuard":preview["sessionGuard"]});
        let mut stale = resume.clone();
        stale["operationId"] = json!(Uuid::new_v4());
        stale["sessionGuard"] = json!("0".repeat(64));
        ensure!(call(stale).await?["status"] == "rejected");
        let result = call(resume.clone()).await?;
        ensure!(result["status"] == "ready", "resume: {}", result["status"]);
        let generation = &result["ownerGeneration"];
        let replay = call(resume).await?;
        ensure!(replay["replayed"] == true && replay["ownerGeneration"] == *generation);
        let catalog = call(json!({"action":"skills", "ownerGeneration":generation})).await?;
        ensure!(catalog["status"] == "skills" && catalog["skills"].is_array());
        ensure!(
            call(json!({"action":"skills", "ownerGeneration":Uuid::new_v4()}))
                .await
                .is_err()
        );
        let unavailable = json!({"action":"send","ownerGeneration":generation,"operationId":Uuid::new_v4(),
            "plugins":["not-loaded-in-the-isolated-profile"],"text":""});
        ensure!(call(unavailable).await?["status"] == "rejected");
        ensure!(
            call(json!({"action":"status","ownerGeneration":Uuid::new_v4()}))
                .await
                .is_err()
        );
        let models = call(
            json!({"action":"models","ownerGeneration":generation,"operationId":Uuid::new_v4()}),
        )
        .await?;
        ensure!(
            models["catalog"]["models"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );
        let state = call(json!({"action":"status","ownerGeneration":generation})).await?;
        ensure!(state["canRename"] == true && state["canCompact"] == true);
        let title = format!("远端会话标题 {}", target["transport"].as_str().unwrap());
        let rename = json!({"action":"rename","ownerGeneration":generation,"operationId":Uuid::new_v4(),
            "sessionGuard":state["sessionGuard"], "title":title});
        let mut expired = rename.clone();
        expired["operationId"] = json!(Uuid::new_v4());
        expired["sessionGuard"] = json!("0".repeat(64));
        ensure!(call(expired).await?["status"] == "rejected");
        ensure!(call(rename.clone()).await?["status"] == "accepted");
        ensure!(call(rename).await?["replayed"] == true);
        let refreshed = console
            .action("claudeSessions", json!({"target":target}))
            .await?;
        ensure!(refreshed["sessions"][0]["id"] == id && refreshed["sessions"][0]["title"] == title);
        let expired_choice = json!({"action":"settings", "ownerGeneration":generation, "operationId":Uuid::new_v4(),
            "selection":{"model":"default","modelCatalogIdentity":models["modelCatalogIdentity"]}});
        ensure!(call(expired_choice).await?["status"] == "rejected");
        let send = json!({"action":"send","ownerGeneration":generation,"operationId":Uuid::new_v4(),"text":"Pick a color"});
        ensure!(call(send.clone()).await?["status"] == "accepted");
        ensure!(call(send.clone()).await?["replayed"] == true);
        let mut changed = send;
        changed["text"] = json!("different bytes");
        ensure!(call(changed).await.is_err());
        let state = || call(json!({"action":"status","ownerGeneration":generation}));
        let wait_for = async |expected: &str| -> Result<()> {
            for _ in 0..50 {
                if state().await?["state"] == expected {
                    return Ok(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            anyhow::bail!("expected {expected}, found {}", state().await?["state"])
        };
        wait_for("approvalRequired").await?;
        let awaiting = state().await?;
        ensure!(awaiting["canCompact"] == false);
        let mut compact = json!({"action":"compact","ownerGeneration":generation,"operationId":Uuid::new_v4(),
            "sessionGuard":awaiting["sessionGuard"]});
        ensure!(call(compact.clone()).await?["status"] == "rejected");
        let requests = call(json!({"action":"approvals","ownerGeneration":generation})).await?;
        let request = &requests["requests"][0];
        ensure!(request["tool"] == "AskUserQuestion");
        let answer = json!({"action":"respond","ownerGeneration":generation,"operationId":Uuid::new_v4(),
            "response":{"requestId":request["id"], "decision":"accept", "answers":{"Pick one":{"answers":["Blue"]}}}});
        ensure!(call(answer.clone()).await?["status"] == "accepted");
        ensure!(call(answer).await?["replayed"] == true);
        wait_for("idle").await?;
        compact["operationId"] = json!(Uuid::new_v4());
        compact["sessionGuard"] = json!("0".repeat(64));
        ensure!(call(compact.clone()).await?["status"] == "rejected");
        compact["operationId"] = json!(Uuid::new_v4());
        compact["sessionGuard"] = state().await?["sessionGuard"].clone();
        ensure!(call(compact.clone()).await?["status"] == "accepted");
        ensure!(call(compact.clone()).await?["replayed"] == true);
        wait_for("idle").await?;
        let done = state().await?;
        ensure!(
            done["lastCompaction"]["operationId"] == compact["operationId"]
                && done["canCompact"] == true,
            "missing manual boundary: {done}"
        );
        let hold = json!({"action":"send","ownerGeneration":generation,"operationId":Uuid::new_v4(),"text":"Wait for interruption"});
        ensure!(call(hold).await?["status"] == "accepted");
        wait_for("running").await?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let stop =
            json!({"action":"stop","ownerGeneration":generation,"operationId":Uuid::new_v4()});
        ensure!(call(stop.clone()).await?["status"] == "accepted");
        ensure!(call(stop).await?["replayed"] == true);
        if target == &wsl {
            ensure!(
                call(json!({"action":"close","ownerGeneration":generation})).await?["status"]
                    == "closed"
            );
            ensure!(state().await.is_err());
        } else {
            revoke_host(&hosts)?;
            ensure!(state().await.is_err());
        }
        eprintln!(
            "{} native Claude preview, resume, rename, stale catalog, receipts, question, compact boundary and stop passed",
            target["transport"]
        );
    }
    console.shutdown_handle().shutdown().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires a disposable Claude project, loopback Messages service, WSL and pinned OpenSSH"]
async fn packaged_claude_creation_keeps_the_new_owner_and_receipt() -> Result<()> {
    use bridge_domain::WslProvider;
    let temp = tempfile::tempdir()?;
    let (console, _, root, user) = remote_fixture(temp.path())?;
    ensure!(env::var("CMB_TEST_CLAUDE_REMOTE").as_deref() == Ok("loopback-only"));
    let profile = bridge_storage::WslProfile::new(
        WslProvider::Claude,
        &env::var("CMB_TEST_WSL_DISTRO")?,
        &user,
        &format!("{root}/.claude"),
        "Isolated Claude",
    )?;
    let wsl = json!({"transport":"wsl", "hostId":profile.id});
    let ssh = json!({"transport":"ssh", "hostId":"ssh:fixture"});
    console
        .directory
        .add_wsl_profile(WslProvider::Claude, profile, None, || Ok(()))?;
    let list = |target: &Value| console.action("claudeSessions", json!({"target":target}));
    let mut sources = Vec::new();
    for target in [&wsl, &ssh] {
        let rows = list(target).await?;
        ensure!(
            rows["sessions"]
                .as_array()
                .is_some_and(|rows| rows.len() == 1)
        );
        sources.push(
            rows["sessions"][0]["id"]
                .as_str()
                .context("missing project")?
                .to_owned(),
        );
    }
    ensure!(sources[0] != sources[1]);
    for (index, target) in [&wsl, &ssh].into_iter().enumerate() {
        let call = |id: &str, command: Value| {
            console.action(
                "claudeRemoteSession",
                json!({"target":target,"id":id,"command":command}),
            )
        };
        let source = &sources[index];
        let preview = call(source, json!({"action":"preview"})).await?;
        let operation = Uuid::new_v4();
        let text = format!("Create remote session {index}");
        let create = json!({"action":"create","operationId":operation,
            "profileIdentity":preview["profileIdentity"],"sessionGuard":preview["sessionGuard"],"text":text,
            "selection":{"model":"claude-sonnet-4-5-20250929","manualModel":true,"modelCatalogIdentity":preview["profileIdentity"]}});
        ensure!(call(&sources[1 - index], create.clone()).await.is_err());
        ensure!(
            call(source, json!({"action":"previewProject","sourceId":source}))
                .await
                .is_err()
        );
        for key in ["cwd", "profileDir", "permissionMode"] {
            let mut forged = create.clone();
            forged[key] = json!("unexpected");
            ensure!(call(source, forged).await.is_err());
        }
        let mut stale = create.clone();
        stale["sessionGuard"] = json!("0".repeat(64));
        ensure!(call(source, stale).await?["status"] == "rejected");
        let mut wrong_model = create.clone();
        wrong_model["selection"]["modelCatalogIdentity"] = json!("0".repeat(64));
        ensure!(call(source, wrong_model).await.is_err());
        let created = call(source, create.clone()).await?;
        ensure!(
            created["status"] == "created" && created["replayed"] == false,
            "{} create status {}",
            target["transport"],
            created["status"]
        );
        let id = created["id"].as_str().context("missing created id")?;
        ensure!(id != source && id.ends_with(&operation.to_string()));
        let generation = &created["ownerGeneration"];
        ensure!(generation.is_string());
        let replay = call(source, create.clone()).await?;
        ensure!(
            replay["replayed"] == true
                && replay["id"] == id
                && replay["ownerGeneration"] == *generation
        );
        let mut conflict = create.clone();
        conflict["text"] = json!("changed");
        ensure!(call(source, conflict).await.is_err());
        let status = json!({"action":"status","ownerGeneration":generation});
        ensure!(call(source, status.clone()).await.is_err());
        let mut idle = false;
        for _ in 0..50 {
            if call(id, status.clone()).await?["state"] == "idle" {
                idle = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        ensure!(idle);
        let models = || {
            call(
                id,
                json!({"action":"models", "ownerGeneration":generation, "operationId":Uuid::new_v4()}),
            )
        };
        let initial = models().await?;
        ensure!(initial["currentModel"] == create["selection"]["model"]);
        let choice = initial["catalog"]["models"]
            .as_array()
            .context("missing models")?
            .iter()
            .find(|row| {
                row["id"].as_str().is_some_and(|id| id.contains("haiku"))
                    && row["efforts"]
                        .as_array()
                        .is_some_and(|levels| levels.contains(&json!("high")))
            })
            .context("missing native Haiku option")?;
        let mut settings = json!({"action":"settings", "ownerGeneration":generation,"operationId":Uuid::new_v4(),
            "selection":{"model":choice["id"],"effort":"high","modelCatalogIdentity":initial["modelCatalogIdentity"]}});
        let mut forged = settings.clone();
        forged["selection"]["permissionMode"] = json!("default");
        ensure!(call(id, forged).await.is_err());
        let (first, duplicate) =
            tokio::try_join!(call(id, settings.clone()), call(id, settings.clone()))?;
        ensure!(
            first["status"] == "accepted"
                && duplicate["status"] == "accepted"
                && first["replayed"] != duplicate["replayed"]
        );
        let current = models().await?;
        ensure!(current["currentModel"] == choice["id"] && current["currentEffort"] == "high");
        ensure!(current["modelCatalogIdentity"] != initial["modelCatalogIdentity"]);
        settings["selection"]["effort"] = json!("auto");
        ensure!(call(id, settings.clone()).await.is_err());
        settings["operationId"] = json!(Uuid::new_v4());
        ensure!(call(id, settings.clone()).await?["status"] == "rejected");
        settings["operationId"] = json!(Uuid::new_v4());
        settings["selection"]["modelCatalogIdentity"] = current["modelCatalogIdentity"].clone();
        ensure!(call(id, settings).await?["status"] == "accepted");
        ensure!(models().await?["currentModel"] == choice["id"]);
        ensure!(
            call(id, json!({"action":"close","ownerGeneration":generation})).await?["status"]
                == "closed"
        );
        let replay = call(source, create).await?;
        ensure!(
            replay["status"] == "created"
                && replay["replayed"] == true
                && replay.get("ownerGeneration").is_none()
        );
        let history = console
            .action("claudeHistory", json!({"target":target,"id":id,"limit":20}))
            .await?;
        ensure!(
            history["messages"].to_string().contains(&text)
                && !history.to_string().contains("fixture-only")
        );
        ensure!(
            list(target).await?["sessions"]
                .as_array()
                .is_some_and(|rows| rows.len() == index + 2)
        );
        eprintln!(
            "{} creation, model and effort change, replay and persisted first message passed",
            target["transport"]
        );
    }
    console.shutdown_handle().shutdown().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires an isolated WSL daemon and a pinned loopback OpenSSH alias to the same fixture"]
async fn packaged_cli_creation_survives_helper_exit_and_checks_target() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (console, hosts, root, user) = remote_fixture(temp.path())?;
    let project_name = env::var("CMB_TEST_CREATION_PROJECT")?;
    ensure!(project_name.starts_with("creation-"));
    let saved = console
        .action(
            "desktopSessions",
            json!({
                "action":"client-profiles","operation":"save","family":"codex","kind":"wsl-cli",
                "distribution":env::var("CMB_TEST_WSL_DISTRO")?,"user":user,
                "home":format!("{root}/.codex"),"label":"Native test"
            }),
        )
        .await?;
    let wsl = saved["entry"].as_str().context("WSL registration failed")?;
    let ssh = "ssh:fixture";
    let projects = |host: &str| json!({"hostId":host,"query":{"operation":"projects"}});
    let wsl_list = console
        .action("codexWslCreation", projects(wsl))
        .await
        .context("WSL projects")?;
    let ssh_list = console
        .action("codexRemoteCreation", projects(ssh))
        .await
        .context("SSH projects")?;
    for list in [&wsl_list, &ssh_list] {
        ensure!(list["projects"].as_array().map(Vec::len) == Some(1));
        ensure!(list["projects"][0]["name"] == project_name && !list.to_string().contains(&root));
    }
    let wsl_key = &wsl_list["projects"][0]["key"];
    let ssh_key = &ssh_list["projects"][0]["key"];
    ensure!(wsl_key != ssh_key);
    let cold = if env::var("CMB_TEST_CREATION_TURNS").as_deref() == Ok("loopback-hold") {
        // The fixture seeds a saved CLI thread through a separate process
        // before starting the shared daemon. Its provenance is known but cold.
        let listing = console
            .action("codexWslSessions", json!({"hostId":wsl}))
            .await?;
        let rows = listing["sessions"]
            .as_array()
            .context("missing seed index")?;
        ensure!(rows.len() == 1 && rows[0]["source"] == "cli");
        Some(Uuid::parse_str(
            rows[0]["id"].as_str().context("missing seed thread")?,
        )?)
    } else {
        None
    };
    for (transport, host, key, other_key, title) in [
        ("Remote", ssh, ssh_key, wsl_key, "SSH 创建"),
        ("Wsl", wsl, wsl_key, ssh_key, ""),
    ] {
        let action = format!("codex{transport}Creation");
        let models = |project: &Value| json!({"hostId":host,"query":{"operation":"models","project":project}});
        ensure!(console.action(&action, models(other_key)).await.is_err());
        let catalog = console
            .action(&action, models(key))
            .await
            .with_context(|| format!("{transport} catalog"))?;
        let model = catalog["models"]
            .as_array()
            .and_then(|rows| rows.last())
            .context("empty catalog")?;
        let mut selection =
            json!({"model":model["id"],"modelCatalogIdentity":catalog["cache"]["identity"]});
        if let Some(effort) = model["efforts"].as_array().and_then(|levels| levels.last()) {
            selection["effort"] = effort.clone();
        }
        let request = Uuid::new_v4();
        let mut input = json!({"hostId":host,"query":{"operation":"create","project":key,"title":title,
            "request":request,"selection":selection}});
        let mut stale = input.clone();
        stale["query"]["selection"]["modelCatalogIdentity"] = json!("0".repeat(64));
        ensure!(console.action(&action, stale).await.is_err());
        let created = console
            .action(&action, input.clone())
            .await
            .with_context(|| format!("{transport} create"))?;
        ensure!(created["requestId"] == request.to_string() && created["replayed"] == false);
        let thread = &created["thread"];
        let replay = console
            .action(&action, input.clone())
            .await
            .context("receipt read")?;
        ensure!(replay["replayed"] == true && replay["thread"] == *thread);
        input["query"]["title"] = json!("Changed");
        ensure!(console.action(&action, input).await.is_err());
        let listed = console
            .action(&format!("codex{transport}Sessions"), json!({"hostId":host}))
            .await?;
        let row = listed["sessions"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"] == *thread))
            .context("thread missing after disconnect")?;
        ensure!(
            row["source"] == "cli" && row["hostId"] == host && row["model_provider"] == "magpie"
        );
        let history = console
            .action(
                &format!("codex{transport}History"),
                json!({"hostId":host,"thread":thread}),
            )
            .await?;
        ensure!(history["session"]["id"] == *thread && history["rows"] == json!([]));
        eprintln!(
            "{transport} verified native project, model, creation, receipt and empty history"
        );
        if let Some(cold) = cold {
            verify_loaded_turn(&console, transport, host, thread, cold).await?;
        }
    }
    revoke_host(&hosts)?;
    ensure!(
        console
            .action("codexRemoteCreation", projects(ssh))
            .await
            .is_err()
    );
    Ok(())
}

// The isolated daemon must use a loopback provider which holds the request
// until the test interrupts it. Only exercise the thread created just above.
async fn verify_loaded_turn(
    console: &Console,
    transport: &str,
    host: &str,
    thread: &Value,
    cold: Uuid,
) -> Result<()> {
    let observe = format!("codex{transport}Observe");
    let send = format!("codex{transport}Send");
    let stop = format!("codex{transport}Stop");
    let target = json!({"hostId":host,"thread":thread});
    // An unknown UUID has no indexed source from which to select an owner.
    ensure!(
        console
            .action(&observe, json!({"hostId":host,"thread":Uuid::new_v4()}))
            .await
            .is_err()
    );
    let unloaded = console
        .action(&observe, json!({"hostId":host,"thread":cold}))
        .await
        .context("indexed cold thread observation")?;
    let observation = |value: &Value| value.get("observation").unwrap_or(value).clone();
    ensure!(
        observation(&unloaded)["loaded"] == false
            && observation(&unloaded)["reason"] == "notLoaded"
            && unloaded["activeTurnId"].is_null()
    );
    let idle = console
        .action(&observe, target.clone())
        .await
        .context("initial observation")?;
    let initial = observation(&idle);
    ensure!(
        initial["loaded"] == true && initial["status"] == "idle",
        "{transport} thread not idle: {:?}",
        initial["reason"]
    );
    ensure!(initial["ownerVerified"] != true && initial["proxyGeneration"].is_null());
    let request = Uuid::new_v4();
    let message = json!({"hostId":host,"thread":thread,"request":request,"text":"isolated turn"});
    let delivery = console
        .action(&send, message.clone())
        .await
        .context("send")?;
    ensure!(
        delivery["delivery"] == "accepted" && delivery["requestId"] == request.to_string(),
        "{transport} send: {:?}",
        delivery["delivery"]
    );
    ensure!(console.action(&send, message.clone()).await? == delivery);
    let mut conflict = message.clone();
    conflict["text"] = json!("changed");
    ensure!(console.action(&send, conflict).await.is_err());
    let active = console
        .action(&observe, target.clone())
        .await
        .context("active observation")?;
    ensure!(
        observation(&active)["status"] == "active",
        "{transport} no active turn"
    );
    let turn = active["activeTurnId"].as_str().context("missing turn ID")?;
    let wrong =
        json!({"hostId":host,"thread":thread,"request":Uuid::new_v4(),"turn":Uuid::new_v4()});
    ensure!(console.action(&stop, wrong).await?["delivery"] == "rejected");
    let cancel = json!({"hostId":host,"thread":thread,"request":Uuid::new_v4(),"turn":turn});
    let receipt = console
        .action(&stop, cancel.clone())
        .await
        .context("stop")?;
    ensure!(
        receipt["delivery"] == "accepted",
        "{transport} stop: {:?}",
        receipt["delivery"]
    );
    ensure!(console.action(&stop, cancel).await? == receipt);
    ensure!(console.action(&send, message).await? == delivery);
    let current = console.action(&observe, target).await?;
    ensure!(observation(&current)["status"] == "idle" && current["activeTurnId"].is_null());
    eprintln!("{transport} verified loaded-only send, exact turn stop and receipt replay");
    Ok(())
}
