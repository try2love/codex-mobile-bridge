//! Exercise the production desktop command and native CLI without real credentials.
use super::*;
use bridge_storage::{AccountSwitchJournal, AccountSwitchPhase};
use std::{env, os::windows::process::CommandExt, process::Command};

const TEST: &str =
    "desktop::client_accounts::tests::windows_claude_cli::isolated_windows_claude_cli";
const FIXTURE: &str = "CMB_TEST_WINDOWS_CLAUDE_CLI";
const ORIGINAL: &str = r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:1","ANTHROPIC_API_KEY":"original-fixture-only","OTHER":"untouched"},"permissions":{"defaultMode":"plan"},"ext":123456789012345678901}"#;

fn run_child(root: &Path, phase: &str, code: i32) -> Result<()> {
    let mut command = Command::new(env::current_exe()?);
    command
        .env_clear()
        .args(["--exact", TEST, "--ignored", "--nocapture"])
        .current_dir(root)
        .env(FIXTURE, phase)
        .env("CLAUDE_CONFIG_DIR", root.join("cli"))
        .env("DISABLE_AUTOUPDATER", "1")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .creation_flags(0x0800_0000);
    for name in ["HOME", "USERPROFILE", "LOCALAPPDATA", "TEMP", "TMP"] {
        command.env(name, root);
    }
    command.env("APPDATA", root.join("roaming"));
    for name in [
        "PATH",
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "ProgramFiles",
    ] {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    ensure!(
        command.status()?.code() == Some(code),
        "Claude CLI test phase {phase} failed"
    );
    Ok(())
}

fn action(state: &Value, operation: &str) -> Value {
    json!({"provider":"claude","action":operation,"nativeRequestId":state["nativeRequestId"],
        "expectedRevision":state["apiArchiveRevision"]})
}

fn switch(state: &Value, id: &Value) -> Value {
    let mut request = action(state, "switch");
    request["id"] = id.clone();
    request["confirmed"] = json!(true);
    request
}

async fn access(console: &Console, request: Value) -> Result<Value> {
    let state = console.action("cliAccess", request).await?;
    ensure!(!state.to_string().contains("fixture-only"));
    Ok(state["claude"].clone())
}

async fn desktop_sync(console: &Console, root: &Path, refuse: bool) -> Result<()> {
    let exe = root.join("Programs/Claude/Claude.exe");
    fs::create_dir_all(exe.parent().unwrap())?;
    fs::copy(env::current_exe()?, exe)?;
    let official = root.join("roaming/Claude");
    fs::create_dir_all(&official)?;
    let config = official.join("claude_desktop_config.json");
    let initial = r#"{"deploymentMode":"1p"}"#;
    fs::write(&config, initial)?;
    let settings = root.join("cli/settings.json");
    let original = fs::read(&settings)?;
    let list = json!({"action":"accounts","provider":"claude","operation":"list"});
    let mut view = console.action("desktopSessions", list.clone()).await?;
    ensure!(
        view["canSyncLocalCli"] == true,
        "missing CLI target: {view}"
    );
    for scheme in ["bearer", "x-api-key"] {
        view = console
            .action(
                "desktopSessions",
                json!({"action":"accounts","provider":"claude",
            "operation":"save-api", "expectedRevision":view["apiArchiveRevision"],
            "name":format!("Desktop {scheme}"),"authScheme":scheme,"baseUrl":"http://127.0.0.1:2",
            "apiKey":"replacement-fixture-only", "models":["test-model", "other-model"]}),
            )
            .await?;
    }
    let choose = |view: &Value, index: usize, sync: bool| {
        let mut change = json!({"action":"accounts","provider":"claude","operation":"switch",
            "nativeRequestId":view["nativeRequestId"], "expectedRevision":view["apiArchiveRevision"],
            "id":view["accounts"][index]["id"]});
        if sync {
            change["syncLocalCli"] = json!(true);
        }
        change
    };
    let registry = root.join("cli/sessions");
    fs::create_dir_all(&registry)?;
    fs::write(registry.join("123.json"), "{}")?;
    assert!(
        console
            .action("desktopSessions", choose(&view, 0, true))
            .await
            .is_err()
    );
    fs::remove_file(registry.join("123.json"))?;
    view = console.action("desktopSessions", list.clone()).await?;
    fs::write(&settings, [original.as_slice(), b" "].concat())?;
    assert!(
        console
            .action("desktopSessions", choose(&view, 0, true))
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&config)?, initial);
    fs::write(&settings, &original)?;
    view = console.action("desktopSessions", list.clone()).await?;
    let request = choose(&view, 0, true);
    view = console.action("desktopSessions", request.clone()).await?;
    assert!(console.action("desktopSessions", request).await.is_err());
    assert_eq!(view["activeId"], view["accounts"][0]["id"]);
    assert!(!view.to_string().contains("fixture-only"));
    assert!(!view.to_string().contains("127.0.0.1"));
    if refuse {
        assert_eq!(view["cliSync"]["status"], "failed");
        assert_eq!(view["cliSync"]["desktopStatus"], "verified");
        assert_eq!(fs::read(&settings)?, original);
        let fresh = console.action("desktopSessions", list).await?;
        assert_eq!(fresh["activeId"], view["activeId"]);
        return Ok(());
    }
    assert_eq!(view["cliSync"]["status"], "verified");
    let applied = fs::read_to_string(&settings)?;
    assert!(applied.contains("ANTHROPIC_AUTH_TOKEN") && applied.contains("test-model"));
    assert!(!applied.contains("other-model") && applied.contains("untouched"));
    let cli = access(console, json!({"action":"list"})).await?;
    assert_eq!(cli["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(cli["activeId"], cli["accounts"][1]["id"]);
    view = console
        .action("desktopSessions", choose(&view, 1, false))
        .await?;
    assert!(view.get("cliSync").is_none());
    assert_eq!(fs::read_to_string(&settings)?, applied);
    let file = native::identity(&settings)?;
    view = console
        .action("desktopSessions", choose(&view, 0, true))
        .await?;
    assert_eq!(view["cliSync"]["status"], "verified");
    assert_eq!(native::identity(&settings)?, file);
    view = console
        .action("desktopSessions", choose(&view, 1, true))
        .await?;
    assert_eq!(view["cliSync"]["status"], "verified");
    let current = fs::read_to_string(&settings)?;
    assert!(current.contains("ANTHROPIC_API_KEY") && !current.contains("ANTHROPIC_AUTH_TOKEN"));
    let cli = access(console, json!({"action":"list"})).await?;
    assert_eq!(cli["accounts"].as_array().unwrap().len(), 3);
    assert_eq!(cli["activeId"], cli["accounts"][2]["id"]);
    Ok(())
}

#[tokio::test]
#[ignore = "requires the native Windows Claude Code CLI auth status command"]
async fn isolated_windows_claude_cli() -> Result<()> {
    let Ok(phase) = env::var(FIXTURE) else {
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join("roaming"))?;
        let home = root.path().join("cli");
        fs::create_dir(&home)?;
        fs::write(home.join("settings.json"), ORIGINAL)?;
        run_child(root.path(), "capture", 0)?;
        run_child(root.path(), "crash", 71)?;
        run_child(root.path(), "recover", 0)?;
        run_child(root.path(), "refuse", 0)?;
        assert!(root.path().join("complete").is_file());
        let sync = tempfile::tempdir()?;
        fs::create_dir(sync.path().join("roaming"))?;
        fs::create_dir(sync.path().join("cli"))?;
        fs::write(sync.path().join("cli/settings.json"), ORIGINAL)?;
        run_child(sync.path(), "sync", 0)?;
        assert!(sync.path().join("complete").is_file());
        return Ok(());
    };
    let root = env::current_dir()?;
    let home = root.join("cli");
    ensure!(env::var_os("CLAUDE_CONFIG_DIR").as_deref() == Some(home.as_os_str()));
    let settings = home.join("settings.json");
    let directory = Directory::open(root.join("bridge"))?;
    let journal = AccountSwitchJournal::open(&directory)?;
    let console = Console::new(directory, root.join("codex"))?;
    let list = json!({"action":"list"});
    let mut state = access(&console, list.clone()).await?;
    ensure!(
        state["nativeRequestId"].is_string(),
        "native account selection unavailable"
    );
    match phase.as_str() {
        "capture" => {
            assert_eq!(state["canImport"], true);
            assert!(!home.join(".claude.json").exists());
            let mut request = action(&state, "importCurrent");
            request["name"] = json!("Original");
            let mut invalid = request.clone();
            invalid["directory"] = json!(home);
            assert!(access(&console, invalid).await.is_err());
            state = access(&console, request.clone()).await?;
            assert!(access(&console, request).await.is_err());
            assert_eq!(state["activeId"], state["accounts"][0]["id"]);
            for scheme in ["bearer", "x-api-key"] {
                state = access(&console,json!({"action":"saveApi","provider":"claude","expectedRevision":state["apiArchiveRevision"],
                    "name":scheme,"baseUrl":"http://127.0.0.1:2","apiKey":"replacement-fixture-only","model":"test-model","authScheme":scheme})).await?;
            }
            let next = switch(&state, &state["accounts"][1]["id"]);
            let mut unconfirmed = next.clone();
            unconfirmed["confirmed"] = json!(false);
            assert!(access(&console, unconfirmed).await.is_err());
            let registry = home.join("sessions");
            fs::create_dir_all(&registry)?;
            fs::write(registry.join("123.json"), "{}")?;
            assert!(access(&console, next).await.is_err());
            fs::remove_file(registry.join("123.json"))?;
            let state = access(&console, list).await?;
            fs::write(&settings, format!("{ORIGINAL} "))?;
            assert!(
                access(&console, switch(&state, &state["accounts"][1]["id"]))
                    .await
                    .is_err()
            );
            assert_eq!(fs::read_to_string(&settings)?, format!("{ORIGINAL} "));
            assert!(!journal.has_unresolved()?);
        }
        "crash" => {
            let next = switch(&state, &state["accounts"][1]["id"]);
            access(&console, next).await?;
            bail!("interruption did not fire");
        }
        "recover" => {
            assert_eq!(state["canRecover"], true);
            let request = journal.unresolved()?[0].request_id();
            let changed = fs::read_to_string(&settings)?;
            let credentials = home.join(".credentials.json");
            fs::write(&credentials, "{}")?;
            let different_login = access(&console, list.clone()).await?;
            assert_ne!(different_login["canRecover"], true);
            assert!(different_login["nativeRequestId"].is_null());
            assert_eq!(fs::read_to_string(&settings)?, changed);
            fs::remove_file(credentials)?;
            assert!(
                changed.contains("ANTHROPIC_AUTH_TOKEN") && !changed.contains("ANTHROPIC_API_KEY")
            );
            fs::write(&settings, format!("{changed} "))?;
            let other = access(&console, list.clone()).await?;
            assert_ne!(other["canRecover"], true);
            let mut recover = action(&state, "recover");
            recover["confirmed"] = json!(true);
            assert!(access(&console, recover).await.is_err());
            assert_eq!(fs::read_to_string(&settings)?, format!("{changed} "));
            fs::write(&settings, &changed)?;
            state = access(&console, list).await?;
            let mut recover = action(&state, "recover");
            recover["confirmed"] = json!(true);
            state = access(&console, recover.clone()).await?;
            assert!(access(&console, recover).await.is_err());
            assert_eq!(state["activeId"], state["accounts"][1]["id"]);
            assert_eq!(fs::read_to_string(&settings)?, changed);
            assert_eq!(
                journal.current(request)?.unwrap().phase(),
                AccountSwitchPhase::Complete
            );
            assert!(journal.claude_restore(request)?.is_none());
            let key = switch(&state, &state["accounts"][2]["id"]);
            state = access(&console, key.clone()).await?;
            assert!(access(&console, key).await.is_err());
            let current = fs::read_to_string(&settings)?;
            assert!(
                current.contains("ANTHROPIC_API_KEY") && !current.contains("ANTHROPIC_AUTH_TOKEN")
            );
            assert!(current.contains("test-model"));
            assert!(access(&console,json!({"action":"delete","provider":"claude","id":state["activeId"],"expectedRevision":state["apiArchiveRevision"]})).await.is_err());
            state = access(&console, switch(&state, &state["accounts"][0]["id"])).await?;
            assert_eq!(state["activeId"], state["accounts"][0]["id"]);
            let restored = fs::read_to_string(&settings)?;
            assert!(
                restored.contains("original-fixture-only") && !restored.contains("ANTHROPIC_MODEL")
            );
            assert!(
                restored.contains("untouched")
                    && restored.contains("123456789012345678901")
                    && restored.contains("plan")
            );
        }
        "sync" => {
            desktop_sync(&console, &root, false).await?;
            assert!(!journal.has_unresolved()?);
            fs::write(root.join("complete"), [])?;
        }
        "refuse" => {
            let original = fs::read(&settings)?;
            let request = switch(&state, &state["accounts"][1]["id"]);
            let id = Uuid::parse_str(request["nativeRequestId"].as_str().unwrap())?;
            assert!(access(&console, request).await.is_err());
            assert_eq!(
                journal.current(id)?.unwrap().phase(),
                AccountSwitchPhase::Restored
            );
            assert_eq!(fs::read(&settings)?, original);
            assert!(journal.claude_restore(id)?.is_none());
            desktop_sync(&console, &root, true).await?;
            assert!(!journal.has_unresolved()?);
            fs::write(root.join("complete"), [])?;
        }
        _ => bail!("unknown fixture"),
    }
    Ok(())
}
