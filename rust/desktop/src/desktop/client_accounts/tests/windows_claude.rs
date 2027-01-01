use super::*;
use bridge_storage::{AccountSwitchJournal, AccountSwitchPhase};
use std::{
    env,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

fn verify_wsl_source(
    console: &Console,
    first: &Value,
    config: &std::path::Path,
    original: &str,
) -> Result<()> {
    use crate::desktop::wsl_import::{Import, Prepared, Sources};
    use bridge_domain::WslProvider;
    use bridge_transport::WslAccountChange;
    let provider = WslProvider::Claude;
    let target = bridge_storage::WslProfile::new(
        provider,
        "Debian",
        "fixture",
        "/home/fixture/.claude",
        "Demo",
    )?;
    let revision = "a".repeat(64);
    let sources = Sources(console.native_accounts.clone());
    let prepare = |target: &bridge_storage::WslProfile, request| {
        sources.prepare(
            &console.local_profiles(),
            provider,
            target,
            &revision,
            request,
        )
    };
    let Prepared::List(list) = prepare(&target, Import::ImportSources {})? else {
        anyhow::bail!("unexpected save")
    };
    ensure!(
        list["sources"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1)
    );
    ensure!(!list.to_string().contains("fixture-claude"));
    let row = &list["sources"][0];
    ensure!(row["id"] == format!("desktop-claude:{}", first.as_str().unwrap()));
    let selected = || Import::ImportApi {
        source_id: row["id"].as_str().unwrap().into(),
        source_identity: row["sourceIdentity"].as_str().unwrap().into(),
    };
    let Prepared::Change(WslAccountChange::SaveApi {
        id,
        name,
        model,
        base_url,
        api_key,
        auth_scheme,
    }) = prepare(&target, selected())?
    else {
        anyhow::bail!("expected a new API")
    };
    ensure!(
        id.is_none() && name == "Native" && model == "native" && base_url == "https://old.invalid"
    );
    ensure!(auth_scheme == "bearer" && api_key == "fixture-claude-old");
    let other = bridge_storage::WslProfile::new(
        provider,
        "Debian",
        "fixture",
        "/home/fixture/other",
        "Other",
    )?;
    ensure!(prepare(&other, selected()).is_err());
    fs::write(config, original.replace("1.00000000000000001", "3"))?;
    ensure!(prepare(&target, selected()).is_err());
    fs::write(config, original)?;
    Ok(())
}

const TEST: &str = "desktop::client_accounts::tests::windows_claude::original_account_commands";
const FIXTURE: &str = "CMB_CLAUDE_ACCOUNT_FIXTURE";

fn command(view: &Value, operation: &str) -> Value {
    json!({"operation":operation,"action":"accounts","provider":"claude","nativeRequestId":view["nativeRequestId"],"expectedRevision":view["apiArchiveRevision"]})
}

fn switch(view: &Value, id: &Value) -> Value {
    let mut action = command(view, "switch");
    action["id"] = id.clone();
    action
}

fn save(view: &Value) -> Value {
    json!({"action":"accounts","provider":"claude","operation":"save-api","expectedRevision":view["apiArchiveRevision"],"apiKey":"fixture-claude-new","name":"Work","baseUrl":"https://new.invalid","authScheme":"x-api-key","models":["test-one","test-two"]})
}

const RECOVERY_TEST: &str =
    "desktop::client_accounts::tests::windows_claude::recover_interrupted_switch";

fn recovery_child(root: &Path, point: &str) -> Result<()> {
    let child = Command::new(env::current_exe()?)
        .args(["--exact", RECOVERY_TEST, "--nocapture"])
        .env(FIXTURE, root)
        .env("LOCALAPPDATA", root.join("local"))
        .env("APPDATA", root.join("roaming"))
        .env("ProgramFiles", root.join("programs"))
        .env_remove("ProgramFiles(x86)")
        .env("CMB_CLAUDE_INTERRUPT", point)
        .creation_flags(0x0800_0000)
        .status()?;
    if point == "driver" {
        ensure!(
            child.success() && root.join("checked").is_file(),
            "recovery driver failed"
        );
    } else {
        ensure!(child.code() == Some(71), "failed to interrupt at {point}");
    }
    Ok(())
}

#[tokio::test]
async fn recover_interrupted_switch() -> Result<()> {
    let Some(root) = env::var_os(FIXTURE) else {
        let root = tempfile::tempdir()?;
        return recovery_child(root.path(), "driver");
    };
    let root = PathBuf::from(root);
    ensure!(
        env::var_os("LOCALAPPDATA") == Some(root.join("local").into_os_string())
            && env::var_os("APPDATA") == Some(root.join("roaming").into_os_string())
    );
    let point = env::var("CMB_CLAUDE_INTERRUPT")?;
    let directory = Directory::open(root.join("bridge"))?;
    let console = Console::new(directory.clone(), root.join(".codex"))?;
    let list = json!({"action":"accounts","provider":"claude","operation":"list"});
    if point != "driver" {
        let view = console.action("desktopSessions", list).await?;
        let action = if point == "rollback" {
            command(&view, "recover")
        } else {
            switch(&view, &view["accounts"][0]["id"])
        };
        console.action("desktopSessions", action).await?;
        anyhow::bail!("switch did not interrupt at {point}");
    }
    let exe = root.join("local/Programs/Claude/Claude.exe");
    let official = root.join("roaming/Claude");
    let third = root.join("local/Claude-3p");
    let library = third.join("configLibrary");
    fs::create_dir_all(exe.parent().unwrap())?;
    fs::copy(env::current_exe()?, &exe)?;
    fs::create_dir_all(&official)?;
    fs::create_dir_all(&library)?;
    let primary = official.join("claude_desktop_config.json");
    let secondary = third.join("claude_desktop_config.json");
    let meta = library.join("_meta.json");
    let original = r#"{"deploymentMode":"1p","other":0.150000}"#;
    let old_id = Uuid::new_v4();
    let old = library.join(format!("{old_id}.json"));
    let index =
        format!(r#"{{"appliedId":"{old_id}","entries":[{{"id":"{old_id}","name":"initial"}}]}}"#);
    fs::write(&primary, original)?;
    fs::write(&old, b"{}")?;
    fs::write(&meta, &index)?;
    let initial = console.action("desktopSessions", list.clone()).await?;
    let saved = console.action("desktopSessions", save(&initial)).await?;
    let selected = &saved["accounts"][0]["id"];
    let journal = AccountSwitchJournal::open(&directory)?;
    for stop in ["gateway", "metadata", "third", "primary"] {
        recovery_child(&root, stop)?;
        let unresolved = journal.unresolved()?;
        assert_eq!(unresolved.len(), 1);
        let request = unresolved[0].request_id();
        assert_eq!(unresolved[0].phase(), AccountSwitchPhase::Applying);
        assert!(journal.claude_restore(request)?.is_some());
        let view = console.action("desktopSessions", list.clone()).await?;
        assert_eq!(view["canRecover"], true, "{stop}: {view}");
        assert_eq!(view["canSwitch"], false);
        assert_eq!(view["canImport"], false);
        assert!(!view.to_string().contains("fixture-claude-"));
        assert!(!view.to_string().contains(&request.to_string()));
        let mut forged = command(&view, "recover");
        forged["id"] = selected.clone();
        assert!(console.action("desktopSessions", forged).await.is_err());
        assert!(
            console
                .action("desktopSessions", switch(&view, selected))
                .await
                .is_err()
        );
        assert_eq!(
            journal.current(request)?.unwrap().phase(),
            AccountSwitchPhase::Applying
        );
        if stop == "third" {
            let interrupted = fs::read(&meta)?;
            assert!(secondary.exists());
            assert_eq!(fs::read_to_string(&primary)?, original);
            let reviewed = console.action("desktopSessions", list.clone()).await?;
            fs::write(&old, br#"{"external":true}"#)?;
            assert!(
                console
                    .action("desktopSessions", command(&reviewed, "recover"))
                    .await
                    .is_err()
            );
            let blocked = console.action("desktopSessions", list.clone()).await?;
            assert!(blocked["nativeRequestId"].is_null());
            assert_eq!(fs::read(&meta)?, interrupted);
            assert!(secondary.exists());
            fs::write(&old, b"{}")?;
            recovery_child(&root, "rollback")?;
            assert_eq!(
                journal.current(request)?.unwrap().phase(),
                AccountSwitchPhase::Restoring
            );
            assert!(!secondary.exists());
            assert_eq!(fs::read(&meta)?, interrupted);
        }
        let reopened = Console::new(directory.clone(), root.join(".codex"))?;
        let pending = reopened.action("desktopSessions", list.clone()).await?;
        let action = command(&pending, "recover");
        let recovered = reopened.action("desktopSessions", action.clone()).await?;
        assert!(reopened.action("desktopSessions", action).await.is_err());
        assert!(!journal.has_unresolved()?);
        assert!(journal.claude_restore(request)?.is_none());
        let phase = journal.current(request)?.unwrap().phase();
        if stop == "primary" {
            assert_eq!(phase, AccountSwitchPhase::Complete);
            assert_eq!(recovered["activeId"], *selected);
            assert_eq!(fs::read_dir(&library)?.count(), 3);
        } else {
            assert_eq!(phase, AccountSwitchPhase::Restored);
            assert!(recovered["activeId"].is_null());
            assert_eq!(fs::read_to_string(&primary)?, original);
            assert!(!secondary.exists());
            assert_eq!(fs::read_to_string(&meta)?, index);
            assert_eq!(fs::read_dir(&library)?.count(), 2);
        }
    }
    fs::write(root.join("checked"), b"ok")?;
    Ok(())
}

#[tokio::test]
async fn original_account_commands() -> Result<()> {
    let Some(fixture) = env::var_os(FIXTURE) else {
        let root = tempfile::tempdir()?;
        let child = Command::new(env::current_exe()?)
            .args(["--exact", TEST, "--nocapture"])
            .env(FIXTURE, root.path())
            .env("LOCALAPPDATA", root.path().join("local"))
            .env("APPDATA", root.path().join("roaming"))
            .env("ProgramFiles", root.path().join("programs"))
            .env_remove("ProgramFiles(x86)")
            .creation_flags(0x0800_0000)
            .status()?;
        ensure!(
            child.success() && root.path().join("checked").is_file(),
            "isolated Claude actions failed"
        );
        return Ok(());
    };
    let root = PathBuf::from(fixture);
    if env::var_os("CMB_CLAUDE_WAIT").is_some() {
        fs::write(root.join("ready"), "ok")?;
        std::io::stdin().read_line(&mut String::new())?;
        return Ok(());
    }
    ensure!(
        env::var_os("LOCALAPPDATA") == Some(root.join("local").into_os_string())
            && env::var_os("APPDATA") == Some(root.join("roaming").into_os_string())
    );
    let exe = root.join("local/Programs/Claude/Claude.exe");
    fs::create_dir_all(exe.parent().unwrap())?;
    fs::copy(env::current_exe()?, &exe)?;
    let official = root.join("roaming/Claude");
    let third = root.join("local/Claude-3p");
    let library = third.join("configLibrary");
    fs::create_dir_all(&official)?;
    fs::create_dir_all(&library)?;
    let config = official.join("claude_desktop_config.json");
    let third_config = third.join("claude_desktop_config.json");
    let meta = library.join("_meta.json");
    let old_id = Uuid::new_v4();
    let old_gateway = library.join(format!("{old_id}.json"));
    let old_text = r#"{"inferenceProvider":"gateway","inferenceGatewayBaseUrl":"https://old.invalid","inferenceGatewayApiKey":"fixture-claude-old","inferenceModels":[{"name":"native","meta":"preserved"}],"other":2.34000}"#;
    let original = r#"{"deploymentMode":"3p","preferences":{"scale":1.00000000000000001}}"#;
    let index = format!(
        r#"{{"appliedId":"{old_id}","entries":[{{"id":"{old_id}","name":"Old","icon":"blue"}}],"revision":2.40000}}"#
    );
    fs::write(official.join("config.json"), b"official-private")?;
    fs::write(&config, original)?;
    fs::write(&old_gateway, old_text)?;
    fs::write(&meta, &index)?;
    let directory = Directory::open(root.join("private"))?;
    let console = Console::new(directory.clone(), root.join(".codex"))?;
    let list = json!({"action":"accounts","provider":"claude","operation":"list"});
    let initial = console.action("desktopSessions", list.clone()).await?;
    assert_eq!(
        initial["canImport"], true,
        "initial Claude snapshot: {initial}"
    );
    assert_eq!(initial["activeId"], "current-api");
    let mut import = command(&initial, "import-current");
    import["name"] = json!("Native");
    let imported = console.action("desktopSessions", import.clone()).await?;
    assert!(console.action("desktopSessions", import).await.is_err());
    let first = &imported["activeId"];
    assert_eq!(first, &imported["accounts"][0]["id"]);
    let saved = console.action("desktopSessions", save(&imported)).await?;
    let second = &saved["accounts"][1]["id"];
    verify_wsl_source(&console, first, &config, original)?;
    assert_eq!(fs::read_to_string(&meta)?, index);
    assert!(!third_config.exists());
    for key in ["home", "path", "apiKey", "syncLocalCli", "authScheme"] {
        let mut forged = switch(&saved, second);
        forged[key] = json!("ignored");
        assert!(console.action("desktopSessions", forged).await.is_err());
    }
    fs::write(&config, original.replace("1.00000000000000001", "2"))?;
    assert!(
        console
            .action("desktopSessions", switch(&saved, second))
            .await
            .is_err()
    );
    fs::write(&config, original)?;
    let stopped = console.action("desktopSessions", list.clone()).await?;
    let mut child = Command::new(&exe)
        .args(["--exact", TEST])
        .env("CMB_CLAUDE_WAIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while !root.join("ready").exists() {
        ensure!(
            child.try_wait()?.is_none() && std::time::Instant::now() < deadline,
            "test process did not start"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let running = console.action("desktopSessions", list.clone()).await;
    let denied = console
        .action("desktopSessions", switch(&stopped, second))
        .await;
    drop(child.stdin.take());
    ensure!(child.wait()?.success());
    assert_eq!(running?["canSwitch"], false);
    assert!(denied.is_err());
    assert_eq!(fs::read_to_string(&meta)?, index);
    let next = console.action("desktopSessions", list.clone()).await?;
    let action = switch(&next, second);
    let (a, b) = tokio::join!(
        console.action("desktopSessions", action.clone()),
        console.action("desktopSessions", action.clone())
    );
    assert!(a.is_err() || b.is_err());
    let switched = a.or(b)?;
    assert_eq!(switched["activeId"], *second);
    let journal = AccountSwitchJournal::open(&directory)?;
    let request = serde_json::from_value(next["nativeRequestId"].clone())?;
    assert_eq!(
        journal.current(request)?.unwrap().phase(),
        AccountSwitchPhase::Complete
    );
    assert!(journal.claude_restore(request)?.is_none());
    let metadata = fs::read_to_string(&meta)?;
    assert!(metadata.contains("2.40000"));
    let selected: Value = serde_json::from_str(&metadata)?;
    assert_eq!(selected["entries"][0]["icon"], "blue");
    assert_eq!(selected["entries"][1]["id"], selected["appliedId"]);
    let active_file = library.join(format!("{}.json", selected["appliedId"].as_str().unwrap()));
    let gateway: Value = serde_json::from_slice(&fs::read(&active_file)?)?;
    assert_eq!(gateway["inferenceGatewayAuthScheme"], "x-api-key");
    assert_eq!(gateway["inferenceModels"], json!(["test-one", "test-two"]));
    assert_eq!(gateway["inferenceGatewayApiKey"], "fixture-claude-new");
    assert_eq!(fs::read_to_string(&config)?, original);
    assert_eq!(fs::read_to_string(&old_gateway)?, old_text);
    assert_eq!(
        fs::read_to_string(official.join("config.json"))?,
        "official-private"
    );
    let opened = Console::new(directory.clone(), root.join(".codex"))?;
    assert!(opened.action("desktopSessions", action).await.is_err());
    let reopened = opened.action("desktopSessions", list.clone()).await?;
    assert_eq!(reopened["activeId"], *second);
    fs::write(&old_gateway, old_text.replace("preserved", "external"))?;
    assert!(
        opened
            .action("desktopSessions", switch(&reopened, first))
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&meta)?, metadata);
    fs::write(&old_gateway, old_text)?;
    let clean = opened.action("desktopSessions", list.clone()).await?;
    let restored = opened
        .action("desktopSessions", switch(&clean, first))
        .await?;
    assert_eq!(restored["activeId"], *first);
    assert_eq!(fs::read_to_string(&old_gateway)?, old_text);
    assert_eq!(
        serde_json::from_str::<Value>(&fs::read_to_string(&meta)?)?["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for response in [&initial, &imported, &saved, &switched, &restored] {
        for field in [
            "fixture-claude-",
            "official-private",
            "invalid",
            "configLibrary",
            "imported_digest",
            &old_id.to_string(),
        ] {
            assert!(!response.to_string().contains(field));
        }
    }
    let before = fs::read(&meta)?;
    fs::hard_link(&meta, third.join("alias"))?;
    assert_eq!(
        opened.action("desktopSessions", list.clone()).await?["canSwitch"],
        false
    );
    fs::remove_file(third.join("alias"))?;
    fs::create_dir(root.join("roaming/Claude-3p"))?;
    assert_eq!(
        opened.action("desktopSessions", list.clone()).await?["canSwitch"],
        false
    );
    fs::remove_dir(root.join("roaming/Claude-3p"))?;
    let work = root.join("independent");
    fs::create_dir(&work)?;
    fs::write(
        work.join("claude_desktop_config.json"),
        original.replace("3p", "1p"),
    )?;
    let entry=opened.action("desktopSessions",json!({"action":"client-profiles","operation":"save","family":"claude","kind":"desktop-profile","label":"Other","home":work})).await?["entry"].clone();
    let mut separate = list.clone();
    separate["entry"] = entry.clone();
    let blank = opened.action("desktopSessions", separate).await?;
    assert_eq!(blank["canSwitch"], true);
    assert_eq!(blank["canImport"], false);
    let mut save_other = save(&blank);
    save_other["entry"] = entry.clone();
    let other = opened.action("desktopSessions", save_other).await?;
    assert_eq!(other["canSyncLocalCli"], false);
    let mut sync = switch(&other, &other["accounts"][0]["id"]);
    sync["entry"] = entry.clone();
    sync["syncLocalCli"] = json!(true);
    assert!(opened.action("desktopSessions", sync).await.is_err());
    let mut forged = switch(&restored, second);
    forged["entry"] = entry.clone();
    assert!(opened.action("desktopSessions", forged).await.is_err());
    let mut apply = switch(&other, &other["accounts"][0]["id"]);
    apply["entry"] = entry.clone();
    let independent = opened.action("desktopSessions", apply).await?;
    assert_eq!(independent["activeId"], other["accounts"][0]["id"]);
    assert_eq!(
        fs::read_to_string(work.join("claude_desktop_config.json"))?,
        original
    );
    assert!(
        work.join("windows-local/Claude-3p/configLibrary/_meta.json")
            .is_file()
    );
    assert_eq!(fs::read(&meta)?, before);
    fs::write(root.join("checked"), b"ok")?;
    Ok(())
}
