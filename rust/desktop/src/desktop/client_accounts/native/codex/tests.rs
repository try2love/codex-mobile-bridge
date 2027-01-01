use super::*;
#[cfg(target_arch = "x86_64")]
pub(super) mod live;
mod routing;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bridge_storage::Directory;
use std::{env, fs, os::windows::process::CommandExt, process::Command, time::Duration};

const CONFIG: &str = "# preserve this comment\nmodel = 'original'\nservice_tier = 'fast'\n[features]\nshell_tool = true\n";
const AUTH: &[u8] = br#"{"auth_mode":"apikey","OPENAI_API_KEY":"original-test-only"}"#;
const PHASE: &str = "BRIDGE_CODEX_SELECTION_TEST_PHASE";
const TEST: &str = "desktop::client_accounts::native::codex::tests::isolated_codex_native";
const API_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const CHAT_ID: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub(super) fn interrupt(home: &Path, index: usize, data: Option<&[u8]>) {
    let Ok(phase) = env::var(PHASE) else { return };
    if home.canonicalize().unwrap()
        != env::current_dir()
            .unwrap()
            .join("codex")
            .canonicalize()
            .unwrap()
    {
        return;
    }
    let point = if index == files::CONFIG {
        "config"
    } else if data == Some(b"{}") {
        "clear"
    } else {
        "login"
    };
    if phase == point {
        std::process::exit(71);
    }
}

fn open(root: &Path) -> Result<Console> {
    let mut console = Console::new(Directory::open(root.join("bridge"))?, root.join("codex"))?;
    console.set_legacy_data_dir(Some(root.join("legacy")));
    // Other Codex instances on the test machine are outside this fixture.
    console.native_accounts.codex_stopped = || Ok(true);
    Ok(console)
}

async fn list(console: &Console) -> Result<Value> {
    let value = console
        .action("accounts", json!({"entry":"desktop","action":"list"}))
        .await?;
    ensure!(!value.to_string().contains("test-only"));
    Ok(value)
}

async fn add(console: &Console, name: &str) -> Result<Value> {
    let state = list(console).await?;
    console.action("accounts", json!({
        "entry":"desktop","action":"addApi","name":name,"model":"test-model",
        "baseUrl":format!("http://127.0.0.1:8765/{name}/v1"),"apiKey":format!("test-only-{name}"),
        "expectedRevision":state["apiArchiveRevision"],
    })).await?;
    list(console).await
}

fn select(state: &Value, index: usize) -> Value {
    json!({"entry":"desktop","action":"switch","id":state["accounts"][index]["id"],
        "expectedRevision":state["apiArchiveRevision"],"requestId":state["nativeRequestId"],
        "tasksConfirmed":true,"confirmed":true,"syncLocalCli":true,"sharedDaemonConfirmed":true})
}

fn recover(state: &Value) -> Value {
    json!({"entry":"desktop","action":"recover","confirmed":true,"tasksConfirmed":true,
        "expectedRevision":state["apiArchiveRevision"],"requestId":state["nativeRequestId"]})
}

fn fixture(root: &Path) -> Result<()> {
    let home = root.join("codex");
    fs::create_dir(&home)?;
    fs::create_dir_all(root.join("legacy/accounts"))?;
    fs::write(home.join("config.toml"), CONFIG)?;
    fs::write(home.join("auth.json"), AUTH)?;
    Ok(())
}

fn saved_fixture(root: &Path) -> Result<()> {
    let accounts = root.join("legacy/accounts");
    let email = "fixture@example.invalid";
    let claims = json!({"sub":"user", "email":email,
        "https://api.openai.com/auth":{"chatgpt_plan_type":"plus","chatgpt_account_id":"team"}});
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
    let last_refresh =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    let auth = json!({"auth_mode":"chatgpt","OPENAI_API_KEY":null,"last_refresh":last_refresh,"tokens":{
        "id_token":format!("header.{payload}.signature"),"account_id":"team",
        "access_token":"test-only-access", "refresh_token":"test-only-refresh"}});
    let index = json!({"accounts":[
        {"kind":"api","id":API_ID,"name":"Saved API","model":"test-model",
            "baseUrl":"http://127.0.0.1:8765/first/v1"},
        {"kind":"chatgpt","id":CHAT_ID,"name":"Saved ChatGPT","email":email,
            "accountId":"team","tokenOwner":["team","user",email]}
    ]});
    fs::create_dir_all(accounts.join(API_ID))?;
    fs::create_dir_all(accounts.join(CHAT_ID))?;
    fs::write(accounts.join("index.json"), serde_json::to_vec(&index)?)?;
    fs::write(
        accounts.join(API_ID).join("api.json"),
        br#"{"key":"test-only-saved"}"#,
    )?;
    fs::write(
        accounts.join(CHAT_ID).join("auth.json"),
        serde_json::to_vec(&auth)?,
    )?;
    Ok(())
}

#[tokio::test]
async fn saved_api_and_chatgpt_use_the_same_transaction_and_survive_archive_removal() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    saved_fixture(root)?;
    let home = root.join("codex");
    let accounts = root.join("legacy/accounts");
    let saved_login = accounts.join(CHAT_ID).join("auth.json");
    let saved_key = accounts.join(API_ID).join("api.json");
    let index = accounts.join("index.json");
    let originals = [
        fs::read(&index)?,
        fs::read(&saved_key)?,
        fs::read(&saved_login)?,
    ];
    let console = open(root)?;
    let state = list(&console).await?;
    for row in state["accounts"].as_array().unwrap() {
        assert_eq!(row["savedSelectable"], true);
        assert_eq!(row["readOnly"], true);
        assert!(row.get("baseUrl").is_none());
    }
    assert!(!state.to_string().contains("127.0.0.1"));
    let request = select(&state, 0);
    let api = console.action("accounts", request.clone()).await?;
    assert_eq!(api["activeId"], API_ID);
    assert!(console.action("accounts", request).await.is_err());
    ensure!(fs::read_to_string(home.join("auth.json"))?.contains("test-only-saved"));
    let config = fs::read_to_string(home.join("config.toml"))?;
    assert_eq!(config.matches("http://127.0.0.1:8765/first/v1").count(), 2);
    let chat = console.action("accounts", select(&api, 1)).await?;
    assert_eq!(chat["activeId"], CHAT_ID);
    assert!(!chat.to_string().contains("test-only"));
    let config = fs::read_to_string(home.join("config.toml"))?;
    assert!(!config.contains("base_url") && !config.contains("test-model"));
    ensure!(fs::read(home.join("auth.json"))? == originals[2]);
    ensure!(
        [
            fs::read(index)?,
            fs::read(saved_key)?,
            fs::read(saved_login)?
        ] == originals
    );
    drop(console);
    fs::rename(&accounts, root.join("removed"))?;
    let reopened = open(root)?;
    let remaining = list(&reopened).await?;
    assert!(remaining["activeId"].is_null());
    assert_eq!(remaining["accounts"][0]["nativeAccount"], true);
    reopened.action("accounts", select(&remaining, 0)).await?;
    ensure!(fs::read(home.join("auth.json"))? == AUTH);
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, CONFIG);
    Ok(())
}

#[tokio::test]
async fn unconfirmed_desktop_quit_after_listing_blocks_native_account_writes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    let console = open(root)?;
    let state = add(&console, "pending-quit").await?;
    let home = root.join("codex");
    let records = home.join("bridge-desktop-runtime/records");
    fs::create_dir_all(&records)?;
    let receipt = records.join("normal-quit.json");
    // An unreadable or incomplete submitted record is never proof of exit.
    fs::write(&receipt, b"{}")?;
    assert!(console.action("accounts", select(&state, 0)).await.is_err());
    assert_eq!(fs::read(&receipt)?, b"{}");
    assert_eq!(fs::read(home.join("auth.json"))?, AUTH);
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, CONFIG);
    assert!(console.native_accounts.pending()?.is_none());
    assert!(list(&console).await?["nativeRequestId"].is_null());
    Ok(())
}

#[tokio::test]
async fn shared_desktop_initialization_after_listing_excludes_native_account_selection()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    let console = open(root)?;
    let state = add(&console, "initializing").await?;
    let home = root.join("codex");
    let lifecycle = bridge_platform::CodexDesktopLifecycle::acquire(&home)?;
    assert!(console.action("accounts", select(&state, 0)).await.is_err());
    assert_eq!(fs::read(home.join("auth.json"))?, AUTH);
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, CONFIG);
    assert!(console.native_accounts.pending()?.is_none());
    drop(lifecycle);
    let state = list(&console).await?;
    let switched = console.action("accounts", select(&state, 0)).await?;
    assert!(switched["activeId"].is_string());
    Ok(())
}

#[tokio::test]
async fn saved_selection_revalidates_index_credentials_and_directory_before_reservation()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    saved_fixture(root)?;
    let home = root.join("codex");
    let accounts = root.join("legacy/accounts");
    let api = accounts.join(API_ID).join("api.json");
    let login = accounts.join(CHAT_ID).join("auth.json");
    let index = accounts.join("index.json");
    let console = open(root)?;
    for (file, before, after, position) in [
        (&api, "test-only-saved", "test-only-replaced", 0),
        (&login, "test-only-access", "test-only-renewed", 1),
        (&index, "first/v1", "other/v1", 0),
        (&index, "Saved ChatGPT", "Another name", 1),
    ] {
        let state = list(&console).await?;
        let original = fs::read_to_string(file)?;
        fs::write(file, original.replace(before, after))?;
        assert!(
            console
                .action("accounts", select(&state, position))
                .await
                .is_err()
        );
        fs::write(file, original)?;
    }
    let state = list(&console).await?;
    fs::rename(&accounts, root.join("previous"))?;
    saved_fixture(root)?;
    assert!(console.action("accounts", select(&state, 0)).await.is_err());
    let state = list(&console).await?;
    fs::hard_link(&api, root.join("linked"))?;
    assert!(console.action("accounts", select(&state, 0)).await.is_err());
    assert!(list(&console).await?["accounts"][0]["savedSelectable"].is_null());
    fs::remove_file(root.join("linked"))?;
    let state = list(&console).await?;
    let mut fields: Value = serde_json::from_slice(&fs::read(&index)?)?;
    fields["accessManagement"] = json!("external");
    fs::write(&index, serde_json::to_vec(&fields)?)?;
    assert!(console.action("accounts", select(&state, 1)).await.is_err());
    assert!(list(&console).await?["nativeRequestId"].is_null());
    assert!(console.native_accounts.pending()?.is_none());
    ensure!(fs::read(home.join("auth.json"))? == AUTH);
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, CONFIG);
    Ok(())
}

#[tokio::test]
async fn saved_rows_require_a_supported_login_and_unambiguous_ids() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    saved_fixture(root)?;
    let console = open(root)?;
    let accounts = root.join("legacy/accounts");
    let auth = accounts.join(CHAT_ID).join("auth.json");
    let config = root.join("codex/config.toml");
    let original = fs::read_to_string(&auth)?;
    let original_login: Value = serde_json::from_str(&original)?;
    for (path, value) in [
        ("/auth_mode", json!("apikey")),
        ("/OPENAI_API_KEY", json!("test-only-bad")),
        ("/tokens/refresh_token", json!("")),
        ("/last_refresh", Value::Null),
        ("/last_refresh", json!("not a timestamp")),
    ] {
        let mut invalid = original_login.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        fs::write(&auth, serde_json::to_vec(&invalid)?)?;
        let state = list(&console).await?;
        assert!(state["accounts"][1]["savedSelectable"].is_null());
        assert!(console.action("accounts", select(&state, 1)).await.is_err());
    }
    fs::write(&auth, original)?;
    fs::write(&config, "chatgpt_base_url='https://other.invalid/'")?;
    let state = list(&console).await?;
    assert!(state["accounts"][1]["savedSelectable"].is_null());
    assert!(console.action("accounts", select(&state, 1)).await.is_err());
    fs::write(&config, CONFIG)?;
    let private = add(&console, "private").await?;
    let index = accounts.join("index.json");
    let private_id = private["accounts"][2]["id"].as_str().unwrap();
    fs::rename(accounts.join(API_ID), accounts.join(private_id))?;
    fs::write(
        &index,
        fs::read_to_string(&index)?.replace(API_ID, private_id),
    )?;
    assert!(list(&console).await?["nativeRequestId"].is_null());
    ensure!(fs::read(root.join("codex/auth.json"))? == AUTH);
    Ok(())
}

#[tokio::test]
async fn offline_selection_requires_a_current_ticket_and_preserves_the_native_image() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    let home = root.join("codex");
    let console = open(root)?;
    let old = add(&console, "first").await?;
    let snapshot = add(&console, "second").await?;
    ensure!(
        snapshot["nativeRequestId"].is_string(),
        "{:?}",
        snapshot["nativeSwitchBlocker"]
    );
    assert!(console.action("accounts", select(&old, 0)).await.is_err());
    let issue = select(&snapshot, 0);
    for (field, input) in [
        ("tasksConfirmed", json!(false)),
        ("sharedDaemonConfirmed", json!(false)),
        ("home", json!("other")),
        ("confirmed", json!(false)),
    ] {
        let mut invalid = issue.clone();
        invalid[field] = input;
        assert!(console.action("accounts", invalid).await.is_err());
    }
    let first = console.action("accounts", issue.clone()).await?;
    ensure!(first["activeId"] == issue["id"] && first["accounts"][2]["nativeAccount"] == true);
    ensure!(!first.to_string().contains("test-only"));
    assert!(console.action("accounts", issue).await.is_err());
    for change in ["delete", "addApi"] {
        let mut request = json!({"action":change,"entry":"desktop","id":first["activeId"],"expectedRevision":first["apiArchiveRevision"]});
        if change == "addApi" {
            request.as_object_mut().unwrap().extend(json!({"name":"new","model":"other","baseUrl":"http://127.0.0.1:8765/first/v1","apiKey":"test-only-other"}).as_object().unwrap().clone());
        }
        assert!(console.action("accounts", request).await.is_err());
    }
    let second = console.action("accounts", select(&first, 1)).await?;
    assert_eq!(second["activeId"], snapshot["accounts"][1]["id"]);
    let other = root.join("other");
    fs::create_dir(&other)?;
    let move_home = json!({
        "preferences":{"codexHome":other},
        "auth":{"mode":"password","username":"admin","sessionHours":12,"password":bridge_storage::secret()}
    });
    assert!(console.action("save", move_home).await.is_err());
    ensure!(!console.directory.configured());
    let config = fs::read_to_string(home.join("config.toml"))?;
    assert!(
        config.contains("# preserve this comment")
            && !config.contains("test-only")
            && !config.contains("service_tier")
    );
    assert_eq!(config.matches("http://127.0.0.1:8765/second/v1").count(), 2);
    ensure!(fs::read_to_string(home.join("auth.json"))?.contains("test-only-second"));
    drop(console);
    let reopened = open(root)?;
    let selected = list(&reopened).await?;
    assert_eq!(selected["activeId"], second["activeId"]);
    let original = reopened.action("accounts", select(&selected, 2)).await?;
    ensure!(original["activeId"].is_null() && original["accounts"].as_array().unwrap().len() == 2);
    assert_eq!(fs::read(home.join("auth.json"))?, AUTH);
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, CONFIG);
    for file in ["config.toml", "auth.json"] {
        fs::remove_file(home.join(file))?;
    }
    let empty = list(&reopened).await?;
    let active = reopened.action("accounts", select(&empty, 1)).await?;
    reopened.action("accounts", select(&active, 2)).await?;
    ensure!(!home.join("config.toml").exists() && !home.join("auth.json").exists());
    Ok(())
}

#[tokio::test]
async fn independent_selection_is_bound_to_its_registration_until_native_restore() -> Result<()> {
    let root = tempfile::tempdir()?;
    fixture(root.path())?;
    let console = open(root.path())?;
    let work = root.path().join("work");
    fs::create_dir(&work)?;
    fs::write(work.join("config.toml"), CONFIG)?;
    let registered = console
        .action(
            "desktopSessions",
            json!({
                "action":"client-profiles", "operation":"save", "family":"codex",
                "kind":"codex-local", "label":"Work", "home":work
            }),
        )
        .await?;
    let entry = &registered["entry"];
    let query = json!({"entry":entry,"action":"list"});
    let initial = console.action("accounts", query.clone()).await?;
    console
        .action(
            "accounts",
            json!({
                "entry":entry,"action":"addApi","name":"test","model":"test-model",
                "baseUrl":"http://127.0.0.1:8765/work/v1","apiKey":"test-only-work",
                "expectedRevision":initial["apiArchiveRevision"],
            }),
        )
        .await?;
    let reviewed = console.action("accounts", query.clone()).await?;
    assert!(
        console
            .action("accounts", select(&reviewed, 0))
            .await
            .is_err()
    );
    let mut apply = select(&console.action("accounts", query).await?, 0);
    apply["entry"] = entry.clone();
    let active = console.action("accounts", apply).await?;
    let remove = json!({"action":"client-profiles","operation":"remove","family":"codex","entry":entry,"confirmed":true});
    assert!(
        console
            .action("desktopSessions", remove.clone())
            .await
            .is_err()
    );
    let mut restore = select(&active, 1);
    restore["entry"] = entry.clone();
    console.action("accounts", restore).await?;
    console.action("desktopSessions", remove).await?;
    assert_eq!(fs::read_to_string(work.join("config.toml"))?, CONFIG);
    assert!(!work.join("auth.json").exists());
    assert_eq!(fs::read(root.path().join("codex/auth.json"))?, AUTH);
    Ok(())
}

#[tokio::test]
async fn drift_managed_profiles_live_processes_and_unknown_writes_block_selection() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    fixture(root)?;
    let mut console = open(root)?;
    let home = root.join("codex");
    let first = add(&console, "first").await?;
    let config = home.join("config.toml");
    let auth = home.join("auth.json");
    fs::write(&auth, b"{}")?;
    assert!(console.action("accounts", select(&first, 0)).await.is_err());
    fs::write(&auth, AUTH)?;
    for invalid in [
        "profile='work'",
        "model_provider='cc-switch'",
        "openai_base_url='http://127.0.0.1:3425/v1'",
        "model_catalog_json='magpie-models.json'",
        "cli_auth_credentials_store='keyring'",
        "[model_providers.openai]\nenv_key='external'",
    ] {
        fs::write(&config, invalid)?;
        assert!(list(&console).await?["nativeRequestId"].is_null());
    }
    fs::write(&config, CONFIG)?;
    let ticket = list(&console).await?;
    let index = root.join("legacy/accounts/index.json");
    fs::write(&index, br#"{"accessManagement":"external","accounts":[]}"#)?;
    assert!(
        console
            .action("accounts", select(&ticket, 0))
            .await
            .is_err()
    );
    assert!(list(&console).await?["nativeRequestId"].is_null());
    fs::remove_file(index)?;
    let ticket = list(&console).await?;
    console.native_accounts.codex_stopped = || Ok(false);
    assert!(
        console
            .action("accounts", select(&ticket, 0))
            .await
            .is_err()
    );
    assert_eq!(list(&console).await?["nativeSwitchBlocker"], STOPPED);
    console.native_accounts.codex_stopped = || Ok(true);
    let ticket = list(&console).await?;
    let thread = Uuid::new_v4();
    assert!(console.receipts.reserve_resume(thread)?);
    assert!(
        console
            .action("accounts", select(&ticket, 0))
            .await
            .is_err()
    );
    assert_eq!(list(&console).await?["nativeSwitchBlocker"], PENDING);
    console.receipts.finish_resume(thread, true)?;
    assert!(list(&console).await?["nativeRequestId"].is_string());
    let linked = root.join("auth-copy");
    fs::hard_link(&auth, linked)?;
    assert!(list(&console).await?["nativeRequestId"].is_null());
    assert_eq!(fs::read(&auth)?, AUTH);
    assert_eq!(fs::read_to_string(&config)?, CONFIG);
    assert!(console.native_accounts.pending()?.is_none());
    Ok(())
}

fn child(root: &Path, phase: &str, code: i32, exe: &Path) -> Result<()> {
    let mut command = Command::new(env::current_exe()?);
    command
        .env_clear()
        .args(["--exact", TEST, "--ignored", "--nocapture"])
        .current_dir(root)
        .creation_flags(0x0800_0000)
        .env(PHASE, phase)
        .env("BRIDGE_TEST_NATIVE_RUNTIME", exe)
        .env("CODEX_HOME", root.join("codex"))
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1");
    for name in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TMP",
        "TEMP",
    ] {
        command.env(name, root);
    }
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
        "Codex selection phase {phase} failed"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires a packaged Windows Codex CLI and isolated child processes"]
async fn isolated_codex_native() -> Result<()> {
    let Ok(phase) = env::var(PHASE) else {
        let locator = tempfile::tempdir()?;
        let exe = bridge_codex::LocalRuntime::discover(locator.path())?
            .executable()
            .to_owned();
        for (point, saved) in [
            ("clear", false),
            ("config", false),
            ("login", false),
            ("config", true),
            ("login", true),
        ] {
            let root = tempfile::tempdir()?;
            fixture(root.path())?;
            if saved {
                saved_fixture(root.path())?;
            }
            child(root.path(), point, 71, &exe)?;
            let auth = fs::read(root.path().join("codex/auth.json"))?;
            if point != "login" {
                ensure!(auth == b"{}");
            }
            let config = fs::read_to_string(root.path().join("codex/config.toml"))?;
            ensure!((config == CONFIG) == (point == "clear"));
            child(root.path(), "recover", 0, &exe)?;
            ensure!(root.path().join("verified").is_file());
            ensure!(root.path().join("runtime-confirmed").is_file() == (point == "login"));
        }
        let root = tempfile::tempdir()?;
        fixture(root.path())?;
        child(root.path(), "routing", 0, &exe)?;
        ensure!(root.path().join("routing-confirmed").is_file());
        return Ok(());
    };
    let root = env::current_dir()?;
    let home = root.join("codex");
    ensure!(env::var_os("CODEX_HOME").as_deref() == Some(home.as_os_str()));
    let console = open(&root)?;
    if phase == "routing" {
        return routing::exercise(&console, &home, &root).await;
    }
    if phase != "recover" {
        let value = if root.join("legacy/accounts/index.json").is_file() {
            list(&console).await?
        } else {
            add(&console, "first").await?
        };
        console.action("accounts", select(&value, 0)).await?;
        bail!("interruption did not fire");
    }
    let pending = list(&console).await?;
    ensure!(pending["switch"]["phase"] == "interrupted");
    ensure!(console.native_accounts.check_codex_selection().is_err());
    let before = Snapshot::read(&home)?.stamp;
    let receipt_before = console.native_accounts.pending()?.context(UNKNOWN)?;
    let quit = home.join("bridge-desktop-runtime/records/normal-quit.json");
    fs::write(&quit, b"{}")?;
    assert!(console.action("accounts", recover(&pending)).await.is_err());
    ensure!(Snapshot::read(&home)?.stamp == before);
    ensure!(fs::read(&quit)? == b"{}");
    let blocked = list(&console).await?;
    ensure!(blocked["nativeRequestId"].is_null());
    ensure!(console.native_accounts.pending()?.as_ref() == Some(&receipt_before));
    fs::remove_file(quit)?;
    let pending = list(&console).await?;
    let auth = home.join("auth.json");
    let observed = fs::read(&auth)?;
    fs::write(&auth, b"{\"auth_mode\":\"changed\"}")?;
    assert!(console.action("accounts", recover(&pending)).await.is_err());
    ensure!(list(&console).await?["nativeRequestId"].is_null());
    ensure!(fs::read(&auth)? == b"{\"auth_mode\":\"changed\"}");
    fs::write(&auth, observed)?;
    let pending = list(&console).await?;
    let request = recover(&pending);
    let resumed = console.action("accounts", request.clone()).await?;
    assert!(console.action("accounts", request).await.is_err());
    ensure!(console.native_accounts.pending()?.is_none());
    console.native_accounts.check_codex_selection()?;
    if resumed["activeId"].is_null() {
        ensure!(
            fs::read(home.join("auth.json"))? == AUTH
                && fs::read_to_string(home.join("config.toml"))? == CONFIG
        );
    } else {
        let (config, account) = native_read(&home, &root).await?;
        ensure!(config["config"]["model_provider"] == "bridge_api");
        ensure!(config["config"]["model"] == "test-model");
        ensure!(config["config"]["openai_base_url"] == "http://127.0.0.1:8765/first/v1");
        ensure!(
            config["config"]["model_providers"]["bridge_api"]["base_url"]
                == config["config"]["openai_base_url"]
        );
        ensure!(
            account.context("native API account read was skipped")?["account"]["type"] == "apiKey"
        );
        if resumed["activeId"] == API_ID {
            let chat = console.action("accounts", select(&resumed, 1)).await?;
            ensure!(chat["activeId"] == CHAT_ID);
            let before = Snapshot::read(&home)?.stamp;
            let (config, account) = native_read(&home, &root).await?;
            ensure!(config["config"]["model_provider"] == "openai");
            let alias = &config["config"]["model_providers"]["bridge_api"];
            ensure!(alias["name"] == "OpenAI" && alias["requires_openai_auth"] == true);
            ensure!(alias["base_url"].is_null());
            ensure!(config["config"]["openai_base_url"].is_null());
            ensure!(account.is_none());
            let status_temp = root.join("login-status-temp");
            fs::create_dir_all(&status_temp)?;
            let mut command =
                tokio::process::Command::new(env::var_os("BRIDGE_TEST_NATIVE_RUNTIME").unwrap());
            command
                .args(["login", "status"])
                .current_dir(&root)
                .env("CODEX_HOME", &home)
                .env("TEMP", &status_temp)
                .env("TMP", &status_temp)
                .creation_flags(0x0800_0000)
                .kill_on_drop(true);
            let status = tokio::time::timeout(Duration::from_secs(12), command.output()).await??;
            ensure!(
                status.status.success()
                    && status.stdout.is_empty()
                    && std::str::from_utf8(&status.stderr)?.trim() == "Logged in using ChatGPT",
                "native login status did not recognize the isolated ChatGPT login"
            );
            ensure!(Snapshot::read(&home)?.stamp == before);
            let current = list(&console).await?;
            console.action("accounts", select(&current, 2)).await?;
            ensure!(
                fs::read(&auth)? == AUTH && fs::read_to_string(home.join("config.toml"))? == CONFIG
            );
        }
        fs::write(root.join("runtime-confirmed"), b"ok")?;
    }
    fs::write(root.join("verified"), b"ok")?;
    Ok(())
}

async fn launch(
    home: &Path,
    root: &Path,
) -> Result<bridge_codex::app_server_stdio::StdioAppServer> {
    bridge_codex::app_server_stdio::StdioAppServer::launch(
        env::var_os("BRIDGE_TEST_NATIVE_RUNTIME").unwrap(),
        home,
        root,
        Duration::from_secs(12),
    )
    .await
    .map_err(|_| anyhow::anyhow!("native app-server did not initialize"))
}

async fn native_read(home: &Path, root: &Path) -> Result<(Value, Option<Value>)> {
    let mut server = launch(home, root).await?;
    let config = server
        .request("config/read", json!({"includeLayers":false}))
        .await
        .map_err(|_| anyhow::anyhow!("native config/read failed"))?;
    // account/read discovers ChatGPT workspace routing online. Synthetic
    // ChatGPT credentials are checked separately by the current login CLI;
    // they cannot prove the identity of an already-running service cache.
    let account = if config["config"]["model_provider"] == "bridge_api" {
        Some(
            server
                .request("account/read", json!({"refreshToken":false}))
                .await
                .map_err(|_| anyhow::anyhow!("native login state read failed"))?,
        )
    } else {
        None
    };
    server
        .close()
        .await
        .map_err(|_| anyhow::anyhow!("native close failed"))?;
    Ok((config, account))
}
