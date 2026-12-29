use super::*;
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

#[tokio::test]
#[ignore = "uses an explicitly selected running WSL distro with an isolated Linux profile"]
async fn packaged_wsl_registration_and_account_list_use_the_original_desktop_actions() -> Result<()>
{
    let distro = env::var("CMB_TEST_WSL_DISTRO")?;
    let user = env::var("CMB_TEST_WSL_USER")?;
    let source = PathBuf::from(env::var_os("CMB_TEST_WSL_HELPER").context("missing helper")?);
    ensure!(
        bridge_platform::running_distributions()
            .await?
            .contains(&distro)
    );
    ensure!(!user.is_empty() && !user.starts_with('-') && !user.chars().any(char::is_control));
    let temp = tempfile::tempdir()?;
    let package = temp.path().join("Desktop 测试");
    let helper = package.join("resources/remote/bridge-remote-linux-x64");
    fs::create_dir_all(&helper)?;
    for name in ["bridge-remote", "bridge-remote.manifest.json"] {
        fs::copy(source.join(name), helper.join(name))?;
    }
    let directory = Directory::open(temp.path().join("settings"))?;
    fs::create_dir(temp.path().join(".codex"))?;
    let mut console = Console::new(directory.clone(), temp.path().join(".codex"))?;
    console.set_remote_access(RemoteAccess::for_executable(
        &package.join("Codex Mobile Bridge.exe"),
    ));
    let list = console
        .action(
            "desktopSessions",
            json!({"action":"client-profiles","operation":"list"}),
        )
        .await?;
    for family in ["codex", "claude", "deepseek"] {
        assert!(list["capabilities"].as_array().unwrap().iter().any(|cap|
            cap["family"] == family && cap["wslSupported"] == (family != "deepseek")));
    }
    let mut fixture = Command::new("wsl.exe").args(["--distribution",&distro,"--user",&user,"--exec","/bin/sh","-c",r#"set -eu
umask 077
root=$(mktemp -d /tmp/cmb-reg.XXXXXXXX)
case "$root" in /tmp/cmb-reg.????????) ;; *) exit 1 ;; esac
trap 'rm -rf -- "$root"' EXIT
profile="$root/config 1"
mkdir "$profile" "$profile/sessions" "$root/empty"
mkdir -p "$root/claude/projects/demo"
cat > "$root/claude/projects/demo/12345678-1234-4234-9234-123456789012.jsonl" <<'HISTORY'
{"type":"user","uuid":"question","cwd":"/work","sessionId":"12345678-1234-4234-9234-123456789012","message":{"role":"user","content":"question"}}
{"type":"assistant","uuid":"reply","sessionId":"12345678-1234-4234-9234-123456789012","message":{"role":"assistant","content":"answer"}}
{"type":"system","subtype":"turn_duration","parentUuid":"reply","sessionId":"12345678-1234-4234-9234-123456789012","timestamp":"2026-01-01T00:02:05Z","durationMs":125000}
HISTORY
ln -s "$profile" "$root/alias"
printf '%s\n' "$root"
read -r _
test "$(ls -A "$profile")" = sessions
store="$profile/.codex-mobile-bridge-accounts"
mkdir "$store"
printf '%s' '{"version":1,"accounts":[{"id":"aa11aa11aa11aa11aa11aa11aa11aa11","kind":"api","name":"Fixture","key":"PRIVATE","model":"example"}]}' > "$store/store.json"
echo ready
read -r _
test "$(stat -c %a "$store/store.json")" = 600
test "$(stat -c %a "$store")" = 700
test ! -e "$profile/auth.json" && test ! -e "$profile/config.toml"
grep -Fq 'SYNTHETIC_IMPORT_KEY' "$store/store.json"
mv "$profile" "$root/old"
ln -s "$root/empty" "$profile"
echo replaced
read -r _ || true"#]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let mut input = fixture.stdin.take().unwrap();
    let mut output = BufReader::new(fixture.stdout.take().unwrap()).lines();
    let root = output.next().context("no fixture path")??;
    ensure!(root.starts_with("/tmp/cmb-reg."));
    let save = json!({"action":"client-profiles","operation":"save","family":"codex","kind":"wsl-cli",
        "distribution":distro,"user":user,"home":format!("{root}/alias"),"label":"Test WSL"});
    let mut invalid = save.clone();
    invalid["distribution"] = json!(Uuid::new_v4().to_string());
    let error = console
        .action("desktopSessions", invalid)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("未运行"));
    invalid = save.clone();
    invalid["home"] = json!(format!("{root}/empty"));
    assert!(console.action("desktopSessions", invalid).await.is_err());
    assert!(WslTargetRegistry::open(&directory)?.list()?.is_empty());
    let response = console.action("desktopSessions", save.clone()).await?;
    let id = bridge_storage::wsl_target_id(&distro, &user, &format!("{root}/config 1"))?;
    assert_eq!(response, json!({"entry": id}));
    assert!(console.action("desktopSessions", save).await.is_err());
    let inventory = console
        .action("desktopSessions", json!({"action":"clients"}))
        .await?;
    let row = inventory["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(row["kind"], "wsl-cli");
    assert!(!row.to_string().contains(&root));
    writeln!(input, "list")?;
    assert_eq!(output.next().context("missing store")??, "ready");
    let read = json!({"action":"wslAccounts","operation":"list","provider":"codex","entry":id});
    let result = console.action("cliAccess", read.clone()).await?;
    assert_eq!(result["entry"], id);
    assert_eq!(result["accounts"][0]["name"], "Fixture");
    assert_eq!(result["capabilities"]["save"], true);
    assert!(!result.to_string().contains("PRIVATE"));
    let save = json!({"action":"wslAccounts","provider":"codex","entry":id,"operation":"save-api",
        "name":"临时账号","baseUrl":"https://example.invalid/v1","model":"test","apiKey":"PRIVATE_FIXTURE",
        "authScheme":"bearer","expectedRevision":result["storeRevision"]});
    let created = console.action("cliAccess", save.clone()).await?;
    assert_eq!(created["accounts"][1]["name"], "临时账号");
    assert_eq!(
        created["accounts"][1]["baseUrl"],
        "https://example.invalid/v1"
    );
    assert!(!created.to_string().contains("PRIVATE"));
    let duplicate = console.action("cliAccess", save).await.unwrap_err();
    assert!(duplicate.to_string().contains("已变化"));
    let added_id = &created["accounts"][1]["id"];
    let renamed = console.action("cliAccess",json!({"action":"wslAccounts","provider":"codex","entry":id,
        "operation":"rename","name":"Renamed","id":added_id,"expectedRevision":created["storeRevision"]})).await?;
    assert_eq!(renamed["accounts"][1]["name"], "Renamed");
    let removed = console
        .action(
            "cliAccess",
            json!({"action":"wslAccounts","provider":"codex","entry":id,
        "operation":"delete","id":added_id,"expectedRevision":renamed["storeRevision"]}),
        )
        .await?;
    assert_eq!(removed["accounts"], result["accounts"]);
    assert_eq!(
        console.action("cliAccess", read.clone()).await?["accounts"],
        result["accounts"]
    );
    verify_codex_import(&console, &read, &removed).await?;
    verify_claude_history(&console, &distro, &user, &root).await?;
    writeln!(input, "replace")?;
    assert_eq!(output.next().context("no directory change")??, "replaced");
    assert!(console.action("cliAccess", read).await.is_err());
    drop(input);
    ensure!(fixture.wait()?.success());
    Ok(())
}

async fn verify_claude_history(
    console: &Console,
    distro: &str,
    user: &str,
    root: &str,
) -> Result<()> {
    use bridge_domain::WslProvider;
    let profile = bridge_storage::WslProfile::new(
        WslProvider::Claude,
        distro,
        user,
        &format!("{root}/claude"),
        "Isolated Claude",
    )?;
    let target = json!({"transport":"wsl","hostId":profile.id});
    let list = || console.action("claudeSessions", json!({"target":target}));
    ensure!(list().await.is_err());
    console
        .directory
        .add_wsl_profile(WslProvider::Claude, profile, None, || Ok(()))?;
    let sessions = list().await?;
    let row = &sessions["sessions"][0];
    ensure!(row["host"] == target["hostId"] && row["runtime"] == "wsl");
    let page = json!({"id":row["id"],"target":target,"limit":1});
    let history = console.action("claudeHistory", page).await?;
    ensure!(history["readOnly"] == true && history["capabilities"]["resume"] == false);
    let answer = &history["messages"][0];
    ensure!(answer["text"] == "answer" && answer["turnCompletionKnown"] == true);
    ensure!(answer["turnStartedAt"] == 1_767_225_600_000_u64);
    ensure!(answer["turnCompletedAt"] == 1_767_225_725_000_u64);
    ensure!(console.claude_live_sessions.read().await.is_empty());
    Ok(())
}

async fn verify_codex_import(console: &Console, read: &Value, snapshot: &Value) -> Result<()> {
    ensure!(snapshot["capabilities"]["import"] == true);
    let desktop = console
        .action("accounts", json!({"entry":"desktop","action":"list"}))
        .await?;
    let save = json!({"entry":"desktop", "action":"addApi", "name":"Office",
        "expectedRevision":desktop["apiArchiveRevision"], "baseUrl":"http://127.0.0.1:8765/v1",
        "model":"office-model", "apiKey":"SYNTHETIC_IMPORT_KEY"});
    let saved = console.action("accounts", save).await?;
    let mut list = read.clone();
    list["operation"] = json!("import-sources");
    ensure!(console.action("cliAccess", list.clone()).await.is_err());
    list["expectedRevision"] = snapshot["storeRevision"].clone();
    let selection = async || -> Result<Value> {
        let result = console.action("cliAccess", list.clone()).await?;
        ensure!(
            result["sources"]
                .as_array()
                .is_some_and(|rows| rows.len() == 1)
        );
        let row = &result["sources"][0];
        ensure!(row["source"] == "desktop-codex" && row["name"] == "Office");
        ensure!(row.as_object().is_some_and(|row| row.len() == 4));
        ensure!(!result.to_string().contains("SYNTHETIC_IMPORT_KEY"));
        let mut submit = list.clone();
        submit["operation"] = json!("import-api");
        submit["sourceId"] = row["id"].clone();
        submit["sourceIdentity"] = row["sourceIdentity"].clone();
        Ok(submit)
    };
    let old = selection().await?;
    for field in ["apiKey", "baseUrl", "authScheme", "id", "configDir"] {
        let mut forged = old.clone();
        forged[field] = json!("unexpected");
        ensure!(console.action("cliAccess", forged).await.is_err());
    }
    let mut different = old.clone();
    different["sourceId"] = json!("desktop-claude:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    ensure!(console.action("cliAccess", different).await.is_err());
    let change = json!({"entry":"desktop", "action":"addApi", "name":"Office",
        "expectedRevision":saved["apiArchiveRevision"], "id":saved["accounts"][0]["id"],
        "baseUrl":"http://127.0.0.1:8765/v1", "model":"updated-model", "apiKey":"SYNTHETIC_IMPORT_KEY"});
    console.action("accounts", change).await?;
    ensure!(console.action("cliAccess", old).await.is_err());
    let submit = selection().await?;
    let imported = console.action("cliAccess", submit.clone()).await?;
    ensure!(!imported.to_string().contains("SYNTHETIC_IMPORT_KEY"));
    let row = &imported["accounts"][1];
    ensure!(row["name"] == "Office" && row["model"] == "updated-model");
    ensure!(row["baseUrl"] == "http://127.0.0.1:8765/v1" && row["authScheme"] == "bearer");
    ensure!(imported["activeId"] == snapshot["activeId"] && row["active"] == false);
    ensure!(console.action("cliAccess", submit.clone()).await.is_err());
    let mut stale = submit;
    stale["expectedRevision"] = imported["storeRevision"].clone();
    ensure!(console.action("cliAccess", stale).await.is_err());
    ensure!(console.action("cliAccess", read.clone()).await?["accounts"] == imported["accounts"]);
    Ok(())
}
