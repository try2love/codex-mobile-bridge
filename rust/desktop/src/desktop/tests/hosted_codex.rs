//! Actual Tauri commands against the production host and a current native CLI.
use super::*;
mod official;
use bridge_app::ModelCatalogReader;
use bridge_codex::hosted::windows::prepare_ordinary;
use std::{
    env, fs,
    process::Stdio,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

fn approval_stream(name: &str) -> String {
    let item = if name == "file" {
        json!({
            "type":"custom_tool_call", "name":"apply_patch", "id":"fc_patch", "call_id":"call_patch",
            "input":"*** Begin Patch\n*** Add File: hosted-approval-probe.txt\n+isolated probe\n*** End Patch\n"
        })
    } else {
        let arguments = json!({
            "cmd":"New-Item -ItemType File -Path hosted-approval-probe",
            "sandbox_permissions":"require_escalated",
            "justification":"Request approval for the isolated Hosted cancellation probe."
        });
        json!({
            "type":"function_call", "name":"exec_command", "arguments":arguments.to_string(),
            "id":format!("fc_{name}"), "call_id":format!("call_{name}")
        })
    };
    let call = json!({"type":"response.output_item.done", "output_index":0, "item":item});
    let done = json!({"type":"response.completed", "response":{
        "id":format!("resp_{name}"), "object":"response", "status":"completed", "output":[],
        "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}
    }});
    format!("data: {call}\n\ndata: {done}\n\n")
}

async fn exercise_approvals(console: &Console, home: &Path, thread: Uuid) -> Result<()> {
    for winner in ["bridge", "app", "file"] {
        let sent = console.action("codexSessionSend", json!({
            "thread":thread, "id":Uuid::new_v4(), "text":format!("Isolated approval {winner}")
        })).await?;
        ensure!(sent["status"] == "accepted", "Hosted approval turn: {sent}");
        let marker = home.join(format!("{winner}-approval.json"));
        wait(&marker)
            .await
            .with_context(|| format!("App did not receive native approval {winner}"))?;
        let id: Value = serde_json::from_slice(&fs::read(marker)?)?;
        verify_approval(console, home, thread, winner, id, true).await?;
    }
    Ok(())
}

async fn verify_approval(
    console: &Console,
    home: &Path,
    thread: Uuid,
    winner: &str,
    id: Value,
    app_fixture: bool,
) -> Result<()> {
    if winner == "file" {
        // The native item is still pending, so the new subscription did not
        // receive item/started and the item may not yet be in the turn log.
        let detached = console
            .action("codexSessionDetach", json!({"thread":thread}))
            .await?;
        ensure!(detached["detached"] == true);
        let attached = console
            .action(
                "codexSessionResume",
                json!({"thread":thread,"activate":true}),
            )
            .await?;
        ensure!(attached["connected"] == true && attached["resumed"] == false);
    }
    let read = || console.action("codexSessionApprovals", json!({"thread":thread}));
    timeout(Duration::from_secs(10), async {
        loop {
            let result = read().await?;
            let approvals = result["approvals"]
                .as_array()
                .context("missing approvals")?;
            if let Some(approval) = approvals.first() {
                ensure!(result["ownerVerified"] == true && approvals.len() == 1);
                ensure!(approval["id"] == id);
                if approval["supported"] == true {
                    if winner == "file" {
                        ensure!(approval["method"] == "item/fileChange/requestApproval");
                        let changes = approval["params"]["changes"].as_array().context("missing file changes")?;
                        ensure!(changes.len() == 1 && changes[0]["diff"] == "isolated probe\n");
                        let path = changes[0]["path"].as_str().context("missing patch path")?;
                        ensure!(Path::new(path).file_name() == Some("hosted-approval-probe.txt".as_ref()));
                        ensure!(changes[0]["kind"]["type"] == "add");
                        println!("Reconnected native file approval projected the exact path, kind and diff");
                    } else {
                        ensure!(approval["method"] == "item/commandExecution/requestApproval");
                        ensure!(approval["params"]["command"].as_str().is_some_and(|c| c.contains("hosted-approval-probe")));
                    }
                    return Ok::<_, anyhow::Error>(());
                }
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .with_context(|| format!("Bridge did not receive supported native approval {winner}"))??;
    let respond = |decision: &str| {
        console.action(
            "codexSessionRespond",
            json!({
                "thread":thread,"requestId":id,"response":{"decision":decision}
            }),
        )
    };
    if winner == "bridge" {
        ensure!(
            respond("decline").await.is_err(),
            "decision outside the native choices"
        );
    }
    if winner != "app" {
        ensure!(respond("cancel").await?["submitted"] == true);
    }
    if app_fixture {
        fs::write(home.join(format!("{winner}-app-answer")), b"cancel")?;
    }
    timeout(Duration::from_secs(15), async {
        loop {
            let status = console
                .action("codexSessionStatus", json!({"thread":thread}))
                .await?;
            if status["status"] == "idle" && read().await?["approvals"] == json!([]) {
                return Ok::<_, anyhow::Error>(());
            }
            sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .context("Hosted approval did not settle")??;
    ensure!(
        respond("cancel").await.is_err(),
        "replayed a resolved approval"
    );
    ensure!(!home.join("hosted-approval-probe").try_exists()?);
    ensure!(!home.join("hosted-approval-probe.txt").try_exists()?);
    Ok(())
}

pub(super) async fn wait(path: &Path) -> Result<()> {
    timeout(Duration::from_secs(20), async {
        while !path.try_exists()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

pub(super) fn fixture_app(home: &Path) -> Result<Command> {
    let native =
        PathBuf::from(env::var_os("CMB_TEST_CODEX").context("native executable required")?)
            .canonicalize()?;
    let application = home.join("Hosted fixture App.exe");
    let adapter = home.join("bridge-codex-hosted.exe");
    fs::copy(
        env::var_os("CMB_TEST_HOSTED_APP")
            .context("compiled Codex hosted_windows test executable required")?,
        &application,
    )?;
    fs::copy(
        env::var_os("CMB_TEST_HOSTED_ADAPTER").context("production adapter executable required")?,
        &adapter,
    )?;
    let consumer = bridge_platform::current_hosted_process()?.image_path;
    let adapter = prepare_ordinary(home, &application, &native, &adapter, &consumer)?;
    let mut command = Command::new(&application);
    command
        .args(["--exact", "app_process_helper", "--ignored", "--nocapture"])
        .env_clear()
        .current_dir(home)
        .env("CMB_HOSTED_APP_FIXTURE", home)
        .env("CMB_HOSTED_ADAPTER", &adapter)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(fs::File::create(
            home.join("fixture-errors.log"),
        )?))
        .kill_on_drop(true);
    for name in ["PATH", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"] {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    for name in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        command.env(name, home);
    }
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env(name, "http://127.0.0.1:1");
    }
    command
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost");
    Ok(command)
}

async fn exercise_stop(
    console: &Console,
    thread: Uuid,
    model: &IsolatedModel,
    app: &mut tokio::process::Child,
    home: &Path,
) -> Result<()> {
    let send = json!({"thread":thread,"id":Uuid::new_v4(),"text":"Isolated Hosted send"});
    let sent = console.action("codexSessionSend", send.clone()).await?;
    ensure!(sent["status"] == "accepted", "Hosted send: {sent}");
    timeout(Duration::from_secs(15), async {
        while model.calls.load(Ordering::SeqCst) == 0 {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("Hosted native turn never reached the isolated model")?;
    ensure!(console.action("codexSessionSend", send).await?["status"] == "accepted");
    let active = console
        .action("codexSessionStatus", json!({"thread":thread}))
        .await?;
    let turn = active["turn"]
        .as_str()
        .context("Hosted active turn missing")?;
    let stop = console
        .action(
            "codexSessionStop",
            json!({"thread":thread,"id":Uuid::new_v4(),"turn":turn}),
        )
        .await?;
    let _ = model.unblock.send(());
    ensure!(
        stop["status"] == "accepted",
        "Hosted interrupt: {stop}; App status: {:?}; App fixture: {}",
        app.try_wait()?,
        fs::read_to_string(home.join("fixture-errors.log")).unwrap_or_default(),
    );
    timeout(Duration::from_secs(15), async {
        loop {
            let status = console
                .action("codexSessionStatus", json!({"thread":thread}))
                .await?;
            if status["status"] == "idle" {
                return Ok::<_, anyhow::Error>(());
            }
            sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .context("Hosted interrupted turn did not settle")??;
    ensure!(
        model.calls.load(Ordering::SeqCst) == 1,
        "duplicate send reached the model"
    );
    Ok(())
}

async fn exercise_thread_management(console: &Console, thread: &Value) -> Result<()> {
    let connected = console
        .action(
            "codexSessionResume",
            json!({"thread":thread,"activate":true}),
        )
        .await?;
    ensure!(connected["connected"] == true && connected["resumed"] == false);
    let sidebar = console
        .action("codexSessionOrganization", json!({"thread":thread}))
        .await
        .context("reading the App writer's projects and sections")?;
    ensure!(sidebar["id"] == *thread && sidebar["projects"].is_array());
    let section = sidebar["sections"][0]["id"]
        .as_str()
        .context("native section missing")?;
    for (expected, target) in [(None, Some(section)), (Some(section), None)] {
        let result = console
            .action(
                "codexSessionOrganization",
                json!({
                    "id":Uuid::new_v4(), "thread":thread, "kind":"section",
                    "expectedId":expected, "targetId":target
                }),
            )
            .await?;
        ensure!(result["status"] == "confirmed" && result["sectionId"] == json!(target));
    }
    exercise_archive(console, thread).await?;
    console
        .action("codexSessionDetach", json!({"thread":thread}))
        .await?;
    println!("Verified Hosted sidebar and section changes through Tauri");
    Ok(())
}

async fn exercise_archive(console: &Console, thread: &Value) -> Result<()> {
    let archive = json!({"id":Uuid::new_v4(), "thread":thread,"archived":true});
    let archived = console
        .action("codexSessionArchive", archive.clone())
        .await?;
    ensure!(archived["status"] == "confirmed");
    ensure!(console.action("codexSessionArchive", archive).await? == archived);
    let status = console
        .action("codexSessionStatus", json!({"thread":thread}))
        .await?;
    ensure!(status["loaded"] == false && status["turn"].is_null());
    let archived_page = console
        .action("codexSessions", json!({"archived":true}))
        .await?;
    ensure!(archived_page["sessions"][0]["id"] == *thread);
    ensure!(
        console
            .action(
                "codexSessionResume",
                json!({"thread":thread,"activate":true})
            )
            .await
            .is_err()
    );
    let restore = json!({"id":Uuid::new_v4(), "thread":thread, "archived":false});
    let restored = console
        .action("codexSessionArchive", restore.clone())
        .await
        .context("restoring the same thread from the App writer")?;
    ensure!(restored["status"] == "confirmed");
    ensure!(console.action("codexSessionArchive", restore).await? == restored);
    let status = console
        .action("codexSessionStatus", json!({"thread":thread}))
        .await?;
    ensure!(status["loaded"] == false && status["turn"].is_null());
    let page = console
        .action("codexSessions", json!({"archived":false}))
        .await?;
    ensure!(
        page["sessions"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == *thread))
    );
    let repeated = json!({"id":Uuid::new_v4(), "thread":thread, "archived":false});
    ensure!(
        console
            .action("codexSessionArchive", repeated)
            .await
            .is_err()
    );
    println!("Verified single archive, unloaded inspection and restore through Tauri");
    Ok(())
}

struct IsolatedModel {
    calls: Arc<AtomicUsize>,
    unblock: mpsc::Sender<()>,
    _requests: tokio::sync::mpsc::UnboundedReceiver<String>,
}

async fn isolated_model(home: &Path) -> Result<IsolatedModel> {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let (unblock, blocked) = mpsc::channel();
    static BRIDGE_APPROVAL: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| approval_stream("bridge"));
    static APP_APPROVAL: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| approval_stream("app"));
    static FILE_APPROVAL: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| approval_stream("file"));
    let (base, _requests) = serve_http_fixture(move |headers| {
        if !headers.starts_with("POST /v1/responses ") {
            return ("application/json", r#"{"data":[{"id":"fixture-model","object":"model","owned_by":"fixture"}]}"#);
        }
        match counter.fetch_add(1, Ordering::SeqCst) {
            0 => { let _ = tokio::task::block_in_place(|| blocked.recv_timeout(Duration::from_secs(30))); }
            1 => return ("text/event-stream", &BRIDGE_APPROVAL),
            2 => return ("text/event-stream", &APP_APPROVAL),
            3 => return ("text/event-stream", &FILE_APPROVAL),
            _ => {}
        }
        ("text/event-stream", "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_hosted\",\"object\":\"response\",\"status\":\"completed\",\"output\":[],\"usage\":{\"input_tokens\":1,\"output_tokens\":0,\"total_tokens\":1}}}\n\n")
    }).await?;
    // The native CLI only registers apply_patch for models that declare it.
    let catalog = home.join("fixture-models.json");
    fs::write(
        &catalog,
        serde_json::to_vec(&json!({"models":[{
            "slug":"fixture-model", "display_name":"Fixture model", "supported_reasoning_levels":[],
            "shell_type":"unified_exec", "visibility":"list", "supported_in_api":true,
            "priority":1, "base_instructions":"Isolated fixture.", "support_verbosity":false,
            "apply_patch_tool_type":"freeform", "truncation_policy":{"mode":"tokens","limit":10000},
            "experimental_supported_tools":[]
        }]}))?,
    )?;
    let catalog = serde_json::to_string(&catalog)?;
    fs::write(
        home.join("config.toml"),
        format!(
            r#"cli_auth_credentials_store = "file"
model_catalog_json = {catalog}
model_provider = "bridge_api"
model = "fixture-model"
approval_policy = "on-request"
sandbox_mode = "read-only"
[model_providers.bridge_api]
name = "Isolated fixture"
base_url = "{base}/v1"
requires_openai_auth = true
wire_api = "responses"
supports_websockets = false
"#
        ),
    )?;
    fs::write(
        home.join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-hosted-key"}"#,
    )?;
    Ok(IsolatedModel {
        calls,
        unblock,
        _requests,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "set CMB_TEST_CODEX, CMB_TEST_HOSTED_ADAPTER and CMB_TEST_HOSTED_APP to current native fixture binaries"]
async fn tauri_commands_attach_the_app_writer_without_consuming_native_resume_receipts()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path();
    let model = isolated_model(home).await?;
    let mut app = fixture_app(home)?
        .env("CMB_HOSTED_APPROVAL_FIXTURE", "1")
        .spawn()?;
    let started = std::time::Instant::now();
    wait(&home.join("app-thread.json")).await?;
    let record: Value = serde_json::from_slice(&fs::read(home.join("app-thread.json"))?)?;
    let thread = Uuid::parse_str(
        record["thread"]
            .as_str()
            .context("fixture thread missing")?,
    )?;
    let mut console = Console::new(Directory::open(home.join("bridge"))?, home.to_owned())?;
    let original_config = fs::read(home.join("config.toml"))?;
    let original_auth = fs::read(home.join("auth.json"))?;
    let identity = console.action("codexIdentity", Value::Null).await?;
    ensure!(identity["provider"] == "bridge_api" && identity["kind"] == "external");
    ensure!(
        console
            .action("codexIdentity", json!({"source":"cli"}))
            .await
            .is_err()
    );
    let preflight = console.action("codexPreflight", Value::Null).await?;
    ensure!(preflight["status"] == "ready" && preflight["ownerVerified"] == true);
    let profile = console.action("codexProfileSnapshot", Value::Null).await?;
    ensure!(profile["provider"] == "bridge_api" && profile["ownerVerified"] == true);
    ensure!(profile["tokenAccessed"] == false && profile["configWrite"] == false);
    let catalog = console.action("codexCatalog", Value::Null).await?;
    ensure!(
        catalog["status"] == "ready" && catalog["ownerVerified"] == true,
        "catalog: {catalog}"
    );
    ensure!(
        catalog["modelError"].is_null(),
        "catalog read failed: {}",
        catalog["modelError"]
    );
    let accounts = console
        .action("accounts", json!({"action":"list","entry":"desktop"}))
        .await?;
    ensure!(
        accounts["current"]["status"] == "ready" && accounts["current"]["kind"] == "external",
        "account identity unavailable"
    );
    let account_id = accounts["activeId"]
        .as_str()
        .context("active account missing")?;
    let details = console.action(
        "accounts",
        json!({"action":"details","entry":"desktop","id":account_id,"section":"models","refresh":false}),
    ).await?;
    let model_details = details["accounts"]
        .as_array()
        .context("account rows missing")?
        .iter()
        .find(|row| row["id"] == account_id)
        .context("active account row missing")?;
    ensure!(
        model_details["details"]["models"]["status"] == "ready"
            && model_details["details"]["models"]["models"]
                .as_array()
                .is_some_and(|models| models.iter().any(|model| model["id"] == "fixture-model")),
        "original account model details failed: {}",
        model_details["details"]["models"]["error"]
    );
    ensure!(
        console.action("codexQuota", Value::Null).await.is_err(),
        "custom provider was allowed to read native ChatGPT quota"
    );
    ensure!(
        console.live_sessions.read().await.is_empty(),
        "account reads attached a thread"
    );
    ensure!(
        fs::read(home.join("config.toml"))? == original_config
            && fs::read(home.join("auth.json"))? == original_auth,
        "passive account reads changed native configuration or authentication"
    );
    let library = Codex::new(home.to_owned());
    ensure!(
        library.identity_snapshot().await.is_err(),
        "default CLI reader selected Hosted"
    );
    ensure!(
        library.models(thread).await.is_ok(),
        "session models ignored Desktop provenance"
    );
    ensure!(
        library
            .skills(thread, String::new(), 0, 20, Vec::new(), false)
            .await
            .is_ok(),
        "session skills ignored Desktop provenance"
    );
    println!(
        "Hosted account, model and Skill reads verified in {:?}",
        started.elapsed()
    );
    ensure!(
        app.try_wait()?.is_none(),
        "App fixture exited during account reads"
    );
    let status = console
        .action("codexSessionStatus", json!({"thread":thread}))
        .await?;
    ensure!(
        status["loaded"] == true
            && status["source"] == "desktop"
            && status["ownerVerified"] == true
    );
    ensure!(
        console.live_sessions.read().await.is_empty(),
        "passive read attached a session"
    );
    let request = json!({"thread":thread,"activate":true});
    let unloaded = Uuid::parse_str(
        record["unloadedThread"]
            .as_str()
            .context("unloaded thread missing")?,
    )?;
    ensure!(
        console
            .action(
                "codexSessionResume",
                json!({"thread":unloaded,"activate":true})
            )
            .await
            .is_err()
    );
    ensure!(
        console.receipts.reserve_resume(unloaded)?,
        "rejected Hosted attachment reserved a native write receipt"
    );
    for extra in ["source", "home", "endpoint"] {
        let mut invalid = request.clone();
        invalid[extra] = json!("forged");
        ensure!(console.action("codexSessionResume", invalid).await.is_err());
    }
    ensure!(console.receipts.reserve_resume(thread)?);
    let connected = console
        .action("codexSessionResume", request.clone())
        .await?;
    ensure!(
        connected["connected"] == true
            && connected["resumed"] == false
            && connected["source"] == "desktop"
    );
    ensure!(
        !console.receipts.reserve_resume(thread)?,
        "Hosted attach changed a pending native resume receipt"
    );
    let live = console
        .live_sessions
        .read()
        .await
        .get(&thread)
        .cloned()
        .context("live session missing")?;
    let owner = live.owner().await?;
    ensure!(owner.runtime.socket.hosted().is_some());
    exercise_stop(&console, thread, &model, &mut app, home).await?;
    exercise_approvals(&console, home, thread).await?;
    ensure!(
        model.calls.load(Ordering::SeqCst) == 4,
        "unexpected native model calls"
    );
    ensure!(
        console
            .action("codexSessionResume", request.clone())
            .await?["resumed"]
            == false
    );
    let connections = console
        .action("codexSessionConnections", Value::Null)
        .await?;
    ensure!(
        connections["connections"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "App subscription entered CLI hangup management"
    );
    ensure!(
        console
            .action("codexSessionDetach", json!({"thread":thread,"stop":true}))
            .await
            .is_err()
    );
    ensure!(
        console
            .action("codexSessionDetach", json!({"thread":thread}))
            .await?["detached"]
            == true
    );
    ensure!(
        console
            .action("codexSessionDetach", json!({"thread":thread}))
            .await?["detached"]
            == true
    );
    ensure!(live.owner().await.is_err());
    fs::write(home.join("bridge-disconnected"), b"closed")?;
    wait(&home.join("app-survived")).await?;
    let legacy = home.join("legacy");
    let (saved_id, _) = saved_chatgpt_fixture(&legacy)?;
    console.set_legacy_data_dir(Some(legacy));
    let review = console
        .action("codexAccountSwitchPreflight", json!({"id":saved_id}))
        .await?;
    ensure!(review["reason"] == "codex_profile_unsupported" && review["ownerVerified"] == true);
    ensure!(review["profile"]["provider"] == "bridge_api" && review["canSwitch"] == false);
    let runtime = LocalRuntime::discover_for_source(home, Source::Desktop)?;
    let idle =
        observe_idle_runtime(&runtime, Duration::from_secs(5), Duration::from_secs(4)).await?;
    ensure!(idle.loaded_thread_count == 1);
    println!(
        "Hosted account preflight rejected the external provider and idle inspection verified one App thread"
    );
    let create = json!({"id":Uuid::new_v4()});
    let created = console.action("codexSessionCreate", create.clone()).await?;
    ensure!(created["provider"] == "bridge_api" && created["replayed"] == false);
    let receipt = console.action("codexSessionCreate", create).await?;
    ensure!(receipt["replayed"] == true && receipt["thread"] == created["thread"]);
    let status = console
        .action("codexSessionStatus", json!({"thread":created["thread"]}))
        .await?;
    ensure!(
        status["loaded"] == true
            && status["source"] == "desktop"
            && status["ownerVerified"] == true
    );
    ensure!(console.live_sessions.read().await.is_empty());
    println!("Hosted empty thread verified on the App writer, duplicate creation suppressed");
    exercise_thread_management(&console, &created["thread"]).await?;
    let second = console
        .action("codexSessionResume", request.clone())
        .await?;
    ensure!(second["connected"] == true && second["resumed"] == false);
    let second = console
        .live_sessions
        .read()
        .await
        .get(&thread)
        .cloned()
        .context("reconnected session missing")?;
    ensure!(
        second.owner().await?.runtime == owner.runtime,
        "reconnect selected another writer"
    );
    let environment_before = bridge_platform::CodexLaunchEnvironment::open()
        .context("opening ordinary environment before release")?
        .capture()
        .context("reading ordinary environment before release")?;
    let endpoint = bridge_codex::hosted::windows::HostedEndpoint::discover(home)
        .context("discovering account runtime before release")?
        .context("Hosted endpoint missing before release")?;
    let native_process = endpoint.processes().native.process.clone();
    let runtime = console
        .action("accounts", json!({"action":"list","entry":"desktop"}))
        .await
        .context("reading account runtime before release")?;
    ensure!(runtime["readOnlySnapshot"] == true);
    ensure!(runtime["desktopRuntime"]["localDesktop"] == true);
    ensure!(runtime["desktopRuntime"]["currentLaunch"]["state"] == "loaded");
    let released = console
        .action(
            "accounts",
            json!({"action":"releaseDesktopRuntime","entry":"desktop","confirmed":true}),
        )
        .await
        .context("releasing runtime through original account command")?;
    ensure!(released["desktopRuntime"]["disabled"] == true);
    ensure!(released["desktopRuntime"]["initializationSupported"] == true);
    ensure!(released["desktopRuntime"]["currentLaunch"]["state"] == "not-loaded");
    ensure!(released["desktopRuntime"]["preparation"]["state"] == "disabled");
    timeout(Duration::from_secs(5), async {
        while second.owner().await.is_ok() || endpoint.record_path().try_exists()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("account release retained private connection")??;
    ensure!(app.try_wait()?.is_none(), "account release ended the App");
    ensure!(bridge_platform::process_generation_matches(
        native_process.pid,
        &native_process.creation_time_100ns.to_string(),
        None
    )?);
    ensure!(
        bridge_platform::CodexLaunchEnvironment::open()?.capture()? == environment_before,
        "unowned environment changed"
    );
    ensure!(
        fs::read(home.join("config.toml"))? == original_config
            && fs::read(home.join("auth.json"))? == original_auth
    );
    ensure!(console.action("codexIdentity", Value::Null).await.is_err());
    ensure!(
        console
            .action("codexSessionResume", request.clone())
            .await
            .is_err()
    );
    fs::write(home.join("stop-app"), b"eof")?;
    ensure!(
        timeout(Duration::from_secs(20), app.wait())
            .await??
            .success()
    );
    ensure!(second.owner().await.is_err(), "App EOF retained authority");
    ensure!(
        console
            .action("codexSessionCreationModels", Value::Null)
            .await
            .is_err()
    );
    ensure!(
        console
            .action("codexSessionCreate", json!({"id":Uuid::new_v4()}))
            .await
            .is_err()
    );
    ensure!(console.action("codexIdentity", Value::Null).await.is_err());
    ensure!(console.action("codexPreflight", Value::Null).await?["status"] == "blocked");
    ensure!(console.action("codexSessionResume", request).await.is_err());
    ensure!(console.live_sessions.read().await.is_empty());
    ensure!(!console.receipts.reserve_resume(thread)?);
    println!(
        "Tauri commands verified: same-writer account/profile/catalog reads, custom-provider quota refusal, source-bound session models/skills, passive same-writer proof, input rejection, explicit no-resume attach, unloaded refusal, receipt isolation, native text send and duplicate suppression, exact-turn interrupt, independent detach, CLI hangup isolation, reconnect, original account release with private connection revocation and unchanged native files/environment, App writer survival and EOF cleanup"
    );
    Ok(())
}
