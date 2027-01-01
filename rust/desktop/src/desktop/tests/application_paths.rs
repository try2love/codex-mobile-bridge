use super::*;
use crate::client_inventory::paths;
use bridge_platform::{ClientInstallId, ClientInstallProvider, ClientInstallSnapshot};
use std::{
    env, fs,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

fn application(directory: &Path, name: &str) -> Result<PathBuf> {
    fs::create_dir_all(directory.join("resources"))?;
    let file = directory.join(name);
    let binary = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32/sort.exe");
    fs::copy(binary, &file)?;
    fs::write(directory.join("resources/app.asar"), b"test bundle")?;
    Ok(file)
}

fn request(family: &str, path: Option<&Path>, previous: &str) -> Value {
    json!({"action":"client-profiles","operation":"set-application","family":family,
        "surface":"","application":path,"previous":previous})
}

fn list() -> Value {
    json!({"action":"client-profiles","operation":"applications"})
}

#[tokio::test]
async fn original_dialog_uses_local_commands_and_never_reveals_paths_in_inventory() -> Result<()> {
    let root = tempfile::tempdir()?;
    // Keep concurrently running desktop clients out of this disposable install
    // inventory without changing process-wide variables in the test runner.
    const CHILD: &str = "CMB_TEST_APPLICATION_DIALOG";
    if env::var_os(CHILD).is_none() {
        let test = std::thread::current().name().unwrap().to_owned();
        let output = Command::new(env::current_exe()?)
            .args(["--exact", &test, "--nocapture"])
            .env(CHILD, "1")
            .env("LOCALAPPDATA", root.path())
            .env("ProgramFiles", root.path())
            .env("ProgramFiles(x86)", root.path())
            .output()?;
        ensure!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }
    let directory = Directory::open(root.path().join("profile"))?;
    let console = Console::new(directory.clone(), root.path().join("codex"))?;
    let app = application(&root.path().join("custom-install"), "DSH Desktop.exe")?;
    let read = || console.action("desktopSessions", list());
    let rows = read().await?;
    assert_eq!(rows["applications"].as_array().unwrap().len(), 7);
    let save = request("deepseek", Some(&app), "");
    for (key, value) in [
        ("family", json!("claude")),
        ("surface", json!("cli")),
        ("entry", json!("remote")),
        ("application", json!(false)),
        ("application", json!("")),
        ("previous", Value::Null),
        ("application", json!(r"\\host\share\DSH Desktop.exe")),
        ("application", json!(r"C:\dir\data:DSH Desktop.exe")),
    ] {
        let mut invalid = save.clone();
        invalid[key] = value;
        assert!(
            console.action("desktopSessions", invalid).await.is_err(),
            "{key}"
        );
    }
    for key in ["application", "previous", "surface"] {
        let mut invalid = save.clone();
        invalid.as_object_mut().unwrap().remove(key);
        assert!(
            console.action("desktopSessions", invalid).await.is_err(),
            "{key}"
        );
    }
    assert!(!directory.root().join("client-applications.json").exists());
    assert_eq!(
        console.action("desktopSessions", save.clone()).await?,
        json!({"saved": true})
    );
    assert!(console.action("desktopSessions", save).await.is_err());
    let row = read().await?["applications"][2].clone();
    assert_eq!(row["family"], "deepseek");
    assert_eq!(row["application"], json!(app));
    assert_eq!(row["missing"], false);
    let inventory = console
        .action("desktopSessions", json!({"action":"clients"}))
        .await?;
    assert_eq!(inventory["applicationPathsSupported"], true);
    assert!(
        inventory["clients"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "deepseek"
                && row["kind"] == "desktop"
                && row["installed"] == true)
    );
    assert!(!inventory.to_string().contains("custom-install"));
    let images = client_accounts::native::installed_images(
        &console.local_profiles(),
        bridge_storage::ClientFamily::Deepseek,
    )?;
    assert_eq!(images.selected, Some(app.canonicalize()?));
    fs::remove_file(app.parent().unwrap().join("resources/app.asar"))?;
    assert_eq!(read().await?["applications"][2]["missing"], true);
    assert!(
        client_accounts::native::installed_images(
            &console.local_profiles(),
            bridge_storage::ClientFamily::Deepseek
        )
        .is_err()
    );
    console
        .action(
            "desktopSessions",
            request("deepseek", None, app.to_str().unwrap()),
        )
        .await?;
    assert_eq!(read().await?["applications"][2]["application"], "");
    assert!(!directory.root().join("gateway.log").exists());
    Ok(())
}

#[test]
fn legacy_pins_are_read_only_and_reset_survives_reopen() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    let legacy = root.path().join("legacy");
    let settings = legacy.join("desktop-sessions/settings.json");
    let index = legacy.join("accounts/index.json");
    fs::create_dir_all(settings.parent().unwrap())?;
    fs::create_dir_all(index.parent().unwrap())?;
    let codex = application(&root.path().join("codex"), "Codex.exe")?;
    let claude = application(&root.path().join("claude"), "Claude.exe")?;
    let old = json!({"claudeApplication":claude,"enabled":{"claude":false}}).to_string();
    let account = json!({"desktopExecutable":codex,"desktopExecutableSource":"manual", "private":"do-not-project"}).to_string();
    fs::write(&settings, &old)?;
    fs::write(&index, &account)?;
    let run = |value| paths::handle(&directory, Some(&legacy), value, false, empty_scan);
    let rows = run(list())?;
    assert_eq!(rows["applications"][0]["application"], json!(codex));
    assert_eq!(rows["applications"][1]["application"], json!(claude));
    assert!(!rows.to_string().contains("do-not-project"));
    let scan_codex = json!({"action":"client-profiles","operation":"scan-codex","previous":codex});
    assert!(run(scan_codex.clone()).is_err());
    assert!(directory.client_applications()?.codex.is_none());
    let found = application(&root.path().join("registered"), "ChatGPT.exe")?;
    let scan = || {
        Ok(ClientInstallSnapshot {
            available: true,
            clients: vec![ClientInstallProvider {
                id: ClientInstallId::Codex,
                name: "Codex",
                installed: true,
                executables: vec![found.to_string_lossy().into_owned()],
            }],
        })
    };
    let mut invalid = scan_codex.clone();
    invalid["entry"] = json!("remote");
    assert!(paths::handle(&directory, Some(&legacy), invalid, false, scan).is_err());
    paths::handle(&directory, Some(&legacy), scan_codex.clone(), false, scan)?;
    assert!(paths::handle(&directory, Some(&legacy), scan_codex, false, scan).is_err());
    let reset = request("claude", None, claude.to_str().unwrap());
    fs::write(
        &settings,
        json!({"claudeApplication":claude,"enabled":{"claude":true}}).to_string(),
    )?;
    assert!(run(reset.clone()).is_err());
    fs::write(&settings, &old)?;
    run(reset)?;
    let reopened = Directory::open(directory.root())?;
    let rows = paths::handle(&reopened, Some(&legacy), list(), false, empty_scan)?;
    for row in &rows["applications"].as_array().unwrap()[..2] {
        assert_eq!(row["application"], "");
        assert_eq!(row["missing"], false);
    }
    assert_eq!(fs::read_to_string(index)?, account);
    assert_eq!(fs::read_to_string(settings)?, old);
    Ok(())
}

fn empty_scan() -> std::io::Result<ClientInstallSnapshot> {
    Ok(ClientInstallSnapshot {
        available: true,
        clients: vec![],
    })
}

#[test]
fn active_program_and_zcode_login_prevent_replacement() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    let previous = application(&root.path().join("previous"), "ZCode.exe")?;
    let next = application(&root.path().join("next"), "ZCode.exe")?;
    let change = request("zcode", Some(&next), "");
    assert!(paths::handle(&directory, None, change.clone(), true, empty_scan).is_err());
    let scan = || {
        Ok(ClientInstallSnapshot {
            available: true,
            clients: vec![ClientInstallProvider {
                id: ClientInstallId::Zcode,
                name: "ZCode",
                installed: true,
                executables: vec![previous.to_string_lossy().into_owned()],
            }],
        })
    };
    // sort.exe waits for EOF, keeping the old image live until the check finishes.
    let mut child = Command::new(&previous)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let result = paths::handle(&directory, None, change.clone(), false, scan);
    drop(child.stdin.take());
    assert!(child.wait()?.success());
    assert!(result.unwrap_err().to_string().contains("仍在运行"));
    assert!(directory.client_applications()?.zcode.is_none());
    paths::handle(&directory, None, change, false, scan)?;
    assert_eq!(directory.client_applications()?.zcode, Some(next));
    Ok(())
}
