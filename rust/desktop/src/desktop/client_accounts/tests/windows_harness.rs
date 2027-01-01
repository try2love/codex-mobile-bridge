use super::*;
use bridge_storage::{AccountSwitchJournal, AccountSwitchPhase};
use std::{
    env,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

const TEST: &str = "desktop::client_accounts::tests::windows_harness::native_api_actions";
const LAYOUT: &str = "CMB_HARNESS_ACCOUNT_FIXTURE";

fn request(snapshot: &Value, operation: &str) -> Value {
    json!({"action":"accounts","provider":"deepseek","operation":operation,
        "expectedRevision":snapshot["apiArchiveRevision"], "nativeRequestId":snapshot["nativeRequestId"]})
}

#[tokio::test]
async fn native_api_actions() -> Result<()> {
    // A child process owns the test-only installation roots. Cargo's parallel
    // tests and the actual desktop never see these environment changes.
    let Some(fixture) = env::var_os(LAYOUT) else {
        let root = tempfile::tempdir()?;
        let status = Command::new(env::current_exe()?)
            .args(["--exact", TEST, "--nocapture"])
            .env(LAYOUT, root.path())
            .env("LOCALAPPDATA", root.path().join("local"))
            .env("APPDATA", root.path().join("roaming"))
            .env("ProgramFiles", root.path().join("programs"))
            .env_remove("ProgramFiles(x86)")
            .env_remove("DSH_HOME")
            .env_remove("DEEPSEEK_API_KEY")
            .creation_flags(0x0800_0000)
            .status()?;
        ensure!(
            status.success() && root.path().join("checked").exists(),
            "isolated Harness actions failed"
        );
        return Ok(());
    };
    if env::var_os("CMB_WAIT_FOR_HARNESS_EXIT").is_some() {
        fs::write(PathBuf::from(&fixture).join("ready"), b"ready")?;
        std::io::stdin().read_line(&mut String::new())?;
        return Ok(());
    }
    let root = PathBuf::from(fixture);
    let image = root.join("local/Programs/DSH Desktop/DSH Desktop.exe");
    ensure!(
        env::var_os("LOCALAPPDATA") == Some(root.join("local").into_os_string()),
        "unexpected fixture installation root"
    );
    fs::create_dir_all(image.parent().unwrap())?;
    fs::copy(env::current_exe()?, &image)?;
    let directory = Directory::open(root.join("private"))?;
    let console = Console::new(directory.clone(), root.join(".codex"))?;
    let list = json!({"action":"accounts","provider":"deepseek","operation":"list"});
    let home = root.join(".dsh");
    fs::create_dir(&home)?;
    let file = home.join(".credentials.yaml");
    let lock = home.join(".credentials.yaml.lock");
    let original = "version: 1\r\nrefs:\r\n  DEEPSEEK_API_KEY: 'fixture-old'\r\n  OTHER: 'untouched'\r\n# retain\r\nrecords:\r\n  official/default:\r\n    token: fixture-grant\r\n";
    fs::write(&file, original)?;
    let snapshot = console.action("desktopSessions", list.clone()).await?;
    assert_eq!(snapshot["activeId"], "current-api");
    assert_eq!(snapshot["canImport"], true);
    let mut import = request(&snapshot, "import-current");
    import["kind"] = json!("api");
    import["name"] = json!("Existing");
    let imported = console.action("desktopSessions", import.clone()).await?;
    assert!(
        console
            .action("desktopSessions", import.clone())
            .await
            .is_err()
    );
    import["nativeRequestId"] = imported["nativeRequestId"].clone();
    import["expectedRevision"] = imported["apiArchiveRevision"].clone();
    let renamed = console.action("desktopSessions", import).await?;
    assert_eq!(renamed["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(renamed["activeId"], imported["activeId"]);
    assert_eq!(fs::read_to_string(&file)?, original);
    let saved = console
        .action(
            "desktopSessions",
            json!({"action":"accounts","operation":"save-api","provider":"deepseek",
        "name":"Work","apiKey":"fixture-new","expectedRevision":renamed["apiArchiveRevision"]}),
        )
        .await?;
    let id = &saved["accounts"][1]["id"];
    let change = |view: &Value| {
        let mut action = request(view, "switch");
        action["id"] = id.clone();
        action
    };
    for field in ["home", "executable", "apiKey", "syncLocalCli"] {
        let mut invalid = change(&saved);
        invalid[field] = json!("unexpected");
        assert!(console.action("desktopSessions", invalid).await.is_err());
    }
    fs::write(&lock, "native-writer")?;
    assert!(
        console
            .action("desktopSessions", change(&saved))
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&lock)?, "native-writer");
    fs::remove_file(&lock)?;
    let stale = console.action("desktopSessions", list.clone()).await?;
    let external = original.replace("fixture-old", "external");
    fs::write(&file, &external)?;
    assert!(
        console
            .action("desktopSessions", change(&stale))
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&file)?, external);
    fs::write(&file, original)?;
    let stopped = console.action("desktopSessions", list.clone()).await?;
    let mut child = Command::new(&image)
        .args(["--exact", TEST])
        .env("CMB_WAIT_FOR_HARNESS_EXIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while !root.join("ready").exists() {
        ensure!(
            std::time::Instant::now() < deadline && child.try_wait()?.is_none(),
            "helper never became ready"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    let matching = bridge_platform::snapshot_processes_for_executable(&image.canonicalize()?)?;
    ensure!(
        matching.iter().any(|process| process.pid == child.id()),
        "Harness process was missed"
    );
    let running = console.action("desktopSessions", list.clone()).await;
    let denied = console.action("desktopSessions", change(&stopped)).await;
    assert!(child.try_wait()?.is_none());
    drop(child.stdin.take());
    assert!(child.wait()?.success());
    assert_eq!(running?["canSwitch"], false);
    assert!(denied.is_err());
    assert_eq!(fs::read_to_string(&file)?, original);
    let checked = console.action("desktopSessions", list.clone()).await?;
    let action = change(&checked);
    let (first, second) = tokio::join!(
        console.action("desktopSessions", action.clone()),
        console.action("desktopSessions", action.clone())
    );
    assert_ne!(first.is_ok(), second.is_ok());
    let switched = first.or(second)?;
    assert_eq!(switched["activeId"], *id);
    assert_eq!(
        fs::read_to_string(&file)?,
        original.replace("'fixture-old'", "\"fixture-new\"")
    );
    assert!(!lock.exists());
    let journal = AccountSwitchJournal::open(&directory)?;
    let receipt = journal
        .current(serde_json::from_value(checked["nativeRequestId"].clone())?)?
        .unwrap();
    assert_eq!(receipt.phase(), AccountSwitchPhase::Complete);
    let reopened = Console::new(directory.clone(), root.join(".codex"))?;
    assert!(reopened.action("desktopSessions", action).await.is_err());
    let active = reopened.action("desktopSessions", list.clone()).await?;
    assert_eq!(active["activeId"], *id);
    for view in [&snapshot, &imported, &saved, &switched, &active] {
        assert!(!view.to_string().contains("fixture-"));
        assert!(!view.to_string().contains(".credentials"));
    }
    fs::hard_link(&file, home.join("alias"))?;
    let blocked = reopened.action("desktopSessions", list.clone()).await?;
    assert_eq!(blocked["canSwitch"], false);
    fs::remove_file(home.join("alias"))?;
    let work = root.join("separate");
    fs::create_dir(&work)?;
    let entry = reopened.action("desktopSessions",json!({"action":"client-profiles","operation":"save","family":"deepseek","kind":"desktop-profile","label":"Separate","home":work})).await?["entry"].clone();
    let mut isolated = list;
    isolated["entry"] = entry.clone();
    let empty = reopened.action("desktopSessions", isolated.clone()).await?;
    assert_eq!(empty["accounts"], json!([]));
    let mut changed = change(&active);
    changed["entry"] = entry;
    assert!(reopened.action("desktopSessions", changed).await.is_err());
    assert_eq!(fs::read_dir(&work)?.count(), 0);
    let save = json!({
        "action":"accounts", "operation":"save-api", "provider":"deepseek", "entry":isolated["entry"],
        "name":"Independent", "apiKey":"fixture-other", "expectedRevision":empty["apiArchiveRevision"]
    });
    let separate = reopened.action("desktopSessions", save).await?;
    let mut apply = request(&separate, "switch");
    apply["entry"] = isolated["entry"].clone();
    apply["id"] = separate["accounts"][0]["id"].clone();
    let applied = reopened.action("desktopSessions", apply).await?;
    assert_eq!(applied["activeId"], separate["accounts"][0]["id"]);
    assert_eq!(
        fs::read_to_string(&file)?,
        original.replace("'fixture-old'", "\"fixture-new\"")
    );
    let data = fs::read(work.join(".credentials.yaml"))?;
    assert_eq!(
        bridge_storage::harness_credentials::ApiSlot::read(&data)?
            .key
            .unwrap()
            .as_str(),
        "fixture-other"
    );

    // A crash after ReplaceFileW must be resolvable even when the only saved
    // row is already active. A normal switch cannot consume the recovery ticket.
    let pending = Uuid::new_v4();
    let previous = receipt.source_fingerprint();
    let expected = receipt.target_fingerprint();
    journal.reserve(pending, receipt.target_id(), previous, expected)?;
    for (from, to) in [
        (
            AccountSwitchPhase::Reserved,
            AccountSwitchPhase::Preflighted,
        ),
        (
            AccountSwitchPhase::Preflighted,
            AccountSwitchPhase::Applying,
        ),
    ] {
        journal.advance(pending, receipt.target_id(), previous, expected, from, to)?;
    }
    let list = json!({"action":"accounts","provider":"deepseek","operation":"list"});
    let fresh = reopened.action("desktopSessions", list.clone()).await?;
    assert_eq!(fresh["canRecover"], true);
    assert_eq!(fresh["canSwitch"], false);
    let mut switch = request(&fresh, "switch");
    switch["id"] = imported["activeId"].clone();
    assert!(reopened.action("desktopSessions", switch).await.is_err());
    assert!(journal.has_unresolved()?);
    let fresh = reopened.action("desktopSessions", list).await?;
    let restore = request(&fresh, "recover");
    let verified = reopened.action("desktopSessions", restore.clone()).await?;
    assert_eq!(verified["activeId"], *id);
    assert!(reopened.action("desktopSessions", restore).await.is_err());
    assert_eq!(
        journal.current(pending)?.unwrap().phase(),
        AccountSwitchPhase::Complete
    );
    assert_eq!(
        fs::read_to_string(&file)?,
        original.replace("'fixture-old'", "\"fixture-new\"")
    );
    fs::write(root.join("checked"), b"ok")?;
    Ok(())
}
