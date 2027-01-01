use super::*;
use crate::desktop::tests::{serve_models, serve_models_with};
use bridge_storage::Directory;
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[cfg(windows)]
mod windows_claude;
#[cfg(windows)]
mod windows_claude_cli;
#[cfg(windows)]
mod windows_harness;

#[tokio::test]
async fn local_claude_cli_archive() -> Result<()> {
    use std::{env, process::Command};
    const TEST: &str = "desktop::client_accounts::tests::local_claude_cli_archive";
    let Some(folder) = env::var_os("CMB_TEST_CLAUDE_CLI_ARCHIVE") else {
        let tmp = tempfile::tempdir()?;
        let status = Command::new(env::current_exe()?)
            .args(["--exact", TEST, "--nocapture"])
            .env("CMB_TEST_CLAUDE_CLI_ARCHIVE", tmp.path())
            .env("CLAUDE_CONFIG_DIR", tmp.path().join("cli"))
            // The archive remains usable on a machine without the native CLI.
            .env("PATH", tmp.path())
            .status()?;
        ensure!(status.success() && tmp.path().join("checked").exists());
        return Ok(());
    };
    let root = PathBuf::from(folder);
    let home = root.join("cli");
    let legacy = root.join("old");
    let open = || -> Result<Console> {
        let mut console = Console::new(Directory::open(root.join("bridge"))?, root.join("codex"))?;
        console.set_legacy_data_dir(Some(legacy.clone()));
        Ok(console)
    };
    let console = open()?;
    let list = json!({"action":"list"});
    assert_eq!(
        console.action("cliAccess", list.clone()).await?["claude"]["available"],
        false
    );
    assert!(!home.exists());
    fs::create_dir(&home)?;
    let inventory = console
        .action("desktopSessions", json!({"action":"clients"}))
        .await?;
    let rows: Vec<_> = inventory["clients"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|client| client["id"] == "claude")
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["cliAvailable"], true);
    assert_eq!(rows[0]["localCliAvailable"], true);
    if rows[0]["installed"] == false {
        assert_eq!(rows[0]["kind"], "claude-cli");
        assert_eq!(rows[0]["capabilities"]["accounts"], false);
        assert!(!rows[0]["canConfirmQuit"].as_bool().unwrap_or_default());
    }
    let index = legacy.join("cli-access/index.json");
    fs::create_dir_all(index.parent().unwrap())?;
    let old = json!({"activeClaude":"a".repeat(32), "claude":[
        {"id":"a".repeat(32),"name":"Saved","kind":"api","directory":home,"secretPath":"hidden-secret-path"},
        {"id":"b".repeat(32),"name":"Other","kind":"native","directory":root.join("other")}
    ]}).to_string();
    fs::write(&index, &old)?;
    let initial = console.action("cliAccess", list.clone()).await?;
    let initial = &initial["claude"];
    assert_eq!(initial["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(initial["accounts"][0]["readOnly"], true);
    assert!(initial["activeId"].is_null() && !initial.to_string().contains("hidden-secret-path"));
    let (url, mut hits) = serve_models(r#"{"data":[{"id":"model/a"}]}"#).await?;
    let request = json!({"action":"saveApi","provider":"claude","expectedRevision":initial["apiArchiveRevision"],
        "name":"Local", "apiKey":"isolated-fixture-key", "authScheme":"x-api-key", "baseUrl":url,"model":""});
    for (field, value) in [
        ("entry", json!("wsl")),
        ("directory", json!(home)),
        ("provider", json!("codex")),
        ("action", json!("switch")),
        ("action", json!("importCurrent")),
        ("model", json!("two models")),
    ] {
        let mut invalid = request.clone();
        invalid[field] = value;
        assert!(console.action("cliAccess", invalid).await.is_err());
    }
    let (a, b) = tokio::join!(
        console.action("cliAccess", request.clone()),
        console.action("cliAccess", request.clone())
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let saved = a.or(b)?;
    assert_eq!(saved["claude"]["accounts"][0]["name"], "Local");
    assert_eq!(saved["claude"]["canSwitch"], false);
    assert!(!saved.to_string().contains("isolated-fixture-key"));
    assert!(hits.is_empty());
    drop(console);
    let console = open()?;
    assert_eq!(console.action("cliAccess", list.clone()).await?, saved);
    let id = &saved["claude"]["accounts"][0]["id"];
    let revision = &saved["claude"]["apiArchiveRevision"];
    let probe = json!({"action":"models","provider":"claude","id":id,"expectedRevision":revision});
    let models = console.action("cliAccess", probe.clone()).await?;
    assert_eq!(models["probe"]["models"], json!(["model/a"]));
    let headers = hits.try_recv()?.to_ascii_lowercase();
    assert!(
        headers.starts_with("get /v1/models http/")
            && headers.contains("x-api-key: isolated-fixture-key")
    );
    assert!(!headers.contains("authorization:"));
    let mut update = request;
    update["expectedRevision"] = revision.clone();
    update["id"] = id.clone();
    update["authScheme"] = json!("bearer");
    update["apiKey"] = json!("");
    assert!(console.action("cliAccess", update.clone()).await.is_err());
    update["apiKey"] = json!("replacement-fixture-key");
    update["model"] = json!("model/a");
    let updated = console.action("cliAccess", update).await?;
    assert!(console.action("cliAccess", probe.clone()).await.is_err());
    assert!(hits.is_empty());
    let mut test = probe.clone();
    test["action"] = json!("test");
    test["expectedRevision"] = updated["claude"]["apiArchiveRevision"].clone();
    let checked = console.action("cliAccess", test).await?;
    assert_eq!(checked["probe"]["status"], "reachable");
    let headers = hits.try_recv()?.to_ascii_lowercase();
    assert!(
        headers.contains("authorization: bearer replacement-fixture-key")
            && !headers.contains("x-api-key:")
    );
    let remove = json!({"action":"delete","provider":"claude","id":id,"expectedRevision":updated["claude"]["apiArchiveRevision"]});
    fs::rename(&home, root.join("old-cli"))?;
    fs::create_dir(&home)?;
    assert!(console.action("cliAccess", remove.clone()).await.is_err());
    fs::remove_dir(&home)?;
    fs::rename(root.join("old-cli"), &home)?;
    let deleted = console.action("cliAccess", remove).await?;
    assert_eq!(deleted["claude"]["accounts"], initial["accounts"]);
    assert!(fs::read_dir(&home)?.next().is_none());
    assert_eq!(fs::read_to_string(index)?, old);
    fs::write(root.join("checked"), [])?;
    Ok(())
}

async fn claude_fixture(root: &Path) -> Result<(Console, Value, PathBuf)> {
    let home = root.join("independent");
    fs::create_dir_all(&home)?;
    let directory = Directory::open(root.join("bridge"))?;
    let console = Console::new(directory, root.join(".codex"))?;
    #[cfg(not(target_os = "linux"))]
    let entry = console.action("desktopSessions", json!({
        "action":"client-profiles", "operation":"save", "family":"claude", "kind":"desktop-profile",
        "label":"Work", "home":home
    })).await?["entry"].clone();
    // Linux may read an existing registration but cannot add a Desktop profile.
    #[cfg(target_os = "linux")]
    let entry = console.directory.update_client_profiles(None, |entries| {
        let family = ClientFamily::Claude;
        let id = family.registration_id(&home)?;
        entries.push(bridge_storage::ClientProfile {
            family,
            id: id.clone(),
            home: home.clone(),
            label: "Work".into(),
            object_id: crate::client_profiles::directory_identity(&home)?.object_id,
        });
        Ok(json!(id))
    })?;
    let request = json!({"action":"account","provider":"claude","entry":entry,"refresh":false});
    let official = console.action("desktopSessions", request.clone()).await?;
    assert_eq!(official["models"], json!([]));
    assert!(official["notice"].is_string());
    fs::write(
        home.join("claude_desktop_config.json"),
        br#"{"deploymentMode":"3p"}"#,
    )?;
    #[cfg(windows)]
    let library = home.join("windows-local/Claude-3p/configLibrary");
    #[cfg(unix)]
    let library = root.join("independent-3p/configLibrary");
    fs::create_dir_all(&library)?;
    let id = Uuid::new_v4();
    fs::write(
        library.join("_meta.json"),
        json!({"appliedId":id,"entries":[{"id":id,"name":"Team"}]}).to_string(),
    )?;
    Ok((console, request, library.join(format!("{id}.json"))))
}

fn native_config(url: &str) -> Value {
    json!({"inferenceProvider":"gateway", "inferenceGatewayBaseUrl":url,
        "inferenceGatewayApiKey":"test-private-key", "inferenceModels":["configured", {"name":"second"},
            "configured", "invalid model", "test-private-key"]})
}

#[tokio::test]
async fn client_models_query_applied_claude_gateway_and_recheck_cached_identity() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (console, request, config) = claude_fixture(root.path()).await?;
    let (url, mut hits) = serve_models(r#"{"data":[{"id":"route/model","display_name":"Cloud Model","supported_reasoning_levels":["high"]}]}"#).await?;
    let mut gateway = native_config(&url);
    fs::write(&config, gateway.to_string())?;
    let list = json!({"action":"accounts","provider":"claude","entry":request["entry"],"operation":"list"});
    assert_eq!(
        console.action("desktopSessions", list).await?["accounts"],
        json!([])
    );
    for (key, value) in [
        ("entry", Value::Null),
        ("entry", json!("other")),
        ("provider", json!("deepseek")),
        ("baseUrl", json!(url)),
        ("apiKey", json!("other")),
        ("refresh", json!(1)),
        ("home", json!(root.path())),
    ] {
        let mut bad = request.clone();
        bad[key] = value;
        assert!(console.action("desktopSessions", bad).await.is_err());
    }
    assert!(hits.is_empty());
    let result = console.action("desktopSessions", request.clone()).await?;
    let headers = hits.try_recv()?.to_ascii_lowercase();
    assert!(
        headers.starts_with("get /v1/models http/")
            && headers.contains("authorization: bearer test-private-key")
    );
    assert!(headers.contains("anthropic-version: 2023-06-01") && !headers.contains("x-api-key:"));
    assert_eq!(result["models"][0]["efforts"], json!(["high"]));
    assert_eq!(result["groups"][0]["source"], "upstream-api");
    assert_eq!(result["groups"][0]["name"], "Team");
    assert!(!result.to_string().contains("test-private-key"));
    let cache = fs::read_to_string(
        console
            .directory
            .root()
            .join("claude-desktop-model-catalog.json"),
    )?;
    assert!(!cache.contains("test-private-key") && !cache.contains(&url));
    let reopened = Console::new(console.directory.clone(), root.path().join(".codex"))?;
    assert_eq!(
        reopened.action("desktopSessions", request.clone()).await?,
        result
    );
    assert!(hits.is_empty());
    let mut refresh = request.clone();
    refresh["refresh"] = json!(true);
    reopened.action("desktopSessions", refresh).await?;
    assert!(hits.try_recv().is_ok());
    gateway["inferenceGatewayBaseUrl"] = json!(format!("{url}/v1/"));
    gateway["inferenceGatewayAuthScheme"] = json!("x-api-key");
    fs::write(&config, gateway.to_string())?;
    reopened.action("desktopSessions", request).await?;
    let headers = hits.try_recv()?.to_ascii_lowercase();
    assert!(
        headers.starts_with("get /v1/models http/")
            && headers.contains("x-api-key: test-private-key")
    );
    assert!(!headers.contains("authorization:"));
    assert_eq!(fs::read_to_string(config)?, gateway.to_string());
    Ok(())
}

#[tokio::test]
async fn client_models_fail_closed_for_unsafe_or_changed_claude_sources() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (console, request, config) = claude_fixture(root.path()).await?;
    let changed = config.clone();
    let (url, mut hits) = serve_models_with(r#"{"data":[{"id":"too-late"}]}"#, move || {
        fs::write(&changed, native_config("https://other.invalid").to_string()).unwrap();
    })
    .await?;
    for (key, value) in [
        (
            "inferenceGatewayBaseUrl",
            format!("{url}/?secret=test-private-key"),
        ),
        ("inferenceCredentialKind", "dynamic".into()),
        ("inferenceGatewayAuthScheme", "unsupported".into()),
    ] {
        let mut gateway = native_config(&url);
        gateway[key] = json!(value);
        fs::write(&config, gateway.to_string())?;
        let result = console.action("desktopSessions", request.clone()).await?;
        assert_eq!(result["groups"][0]["source"], "desktop-config");
        assert_eq!(result["models"].as_array().unwrap().len(), 2);
        assert!(!result.to_string().contains("test-private-key"));
    }
    fs::write(&config, native_config(&url).to_string())?;
    let linked = root.path().join("other-file");
    fs::hard_link(&config, &linked)?;
    assert!(
        console
            .action("desktopSessions", request.clone())
            .await
            .is_err()
    );
    fs::remove_file(linked)?;
    assert!(hits.is_empty());
    let late = console
        .action("desktopSessions", request.clone())
        .await
        .unwrap_err();
    assert!(late.to_string().contains("账号已切换"));
    assert!(hits.try_recv().is_ok());
    assert!(
        !console
            .directory
            .root()
            .join("claude-desktop-model-catalog.json")
            .exists()
    );
    let (echo, echo_hits) = serve_models(r#"{"data":[{"id":"test-private-key"}]}"#).await?;
    fs::write(&config, native_config(&echo).to_string())?;
    let fallback = console.action("desktopSessions", request.clone()).await?;
    assert_eq!(echo_hits.len(), 1);
    assert_eq!(fallback["groups"][0]["source"], "desktop-config");
    assert!(fallback["modelError"].is_string());
    assert!(!fallback.to_string().contains("test-private-key"));
    fs::write(
        config.parent().unwrap().join("_meta.json"),
        br#"{"appliedId":"../unexpected"}"#,
    )?;
    assert!(console.action("desktopSessions", request).await.is_err());
    Ok(())
}

#[tokio::test]
async fn client_api_archive_binds_revisions_to_the_provider_and_directory() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    let home = root.path().join("work");
    std::fs::create_dir_all(&home)?;
    let console = Console::new(directory.clone(), root.path().join("codex"))?;
    let registration = console.action("desktopSessions", json!({
        "action":"client-profiles", "operation":"save", "family":"deepseek", "kind":"desktop-profile",
        "label":"Work", "home":home
    })).await?;
    let entry = registration["entry"].clone();
    assert_eq!(registration["instance"]["capabilities"]["accounts"], true);
    let list = json!({"action":"accounts","provider":"deepseek","entry":entry,"operation":"list"});
    let empty = console.action("desktopSessions", list.clone()).await?;
    assert_eq!(empty["accounts"], json!([]));
    let save = json!({"action":"accounts", "provider":"deepseek", "entry":entry, "operation":"save-api",
        "expectedRevision":empty["apiArchiveRevision"], "apiKey":"fixture-private", "name":"Official"});
    for key in ["models", "baseUrl", "authScheme", "home", "activate"] {
        let mut invalid = save.clone();
        invalid[key] = json!("forbidden");
        assert!(console.action("desktopSessions", invalid).await.is_err());
    }
    let (first, second) = tokio::join!(
        console.action("desktopSessions", save.clone()),
        console.action("desktopSessions", save)
    );
    assert_ne!(first.is_ok(), second.is_ok());
    let saved = first.or(second)?;
    assert!(!saved.to_string().contains("fixture-private"));
    assert_eq!(saved["accounts"][0]["name"], "Official");
    // An installed and stopped DSH may admit a separate native operation.
    // Saving the archive alone never writes the native credential file.
    assert_eq!(saved["canSwitch"], saved["nativeRequestId"].is_string());
    assert_eq!(saved["canImport"], false);
    let reopened = Console::new(
        Directory::open(directory.root())?,
        root.path().join("codex"),
    )?;
    let current = reopened.action("desktopSessions", list.clone()).await?;
    assert_eq!(current["apiArchiveRevision"], saved["apiArchiveRevision"]);
    assert_eq!(current["accounts"], saved["accounts"]);
    for provider in ["deepseek", "claude"] {
        let own = reopened
            .action(
                "desktopSessions",
                json!({"action":"accounts", "provider":provider, "operation":"list"}),
            )
            .await?;
        assert!(
            own["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["saved"] == false)
        );
        assert_ne!(own["apiArchiveRevision"], saved["apiArchiveRevision"]);
    }
    let mut other = list.clone();
    other["provider"] = json!("claude");
    assert!(reopened.action("desktopSessions", other).await.is_err());
    assert_eq!(std::fs::read_dir(&home)?.count(), 0);
    std::fs::rename(&home, root.path().join("old"))?;
    std::fs::create_dir(&home)?;
    assert!(reopened.action("desktopSessions", list).await.is_err());
    Ok(())
}

#[tokio::test]
async fn client_api_archive_uses_claude_models_and_protects_saved_keys() -> Result<()> {
    let root = tempfile::tempdir()?;
    let console = Console::new(
        Directory::open(root.path().join("profile"))?,
        root.path().join("codex"),
    )?;
    let list = json!({"action":"accounts","provider":"claude","operation":"list"});
    let empty = console.action("desktopSessions", list.clone()).await?;
    let (url, mut requests) =
        serve_models(r#"{"data":[{"id":"route/model","type":"model"}]}"#).await?;
    let saved = console
        .action(
            "desktopSessions",
            json!({
                "action":"accounts", "operation":"save-api", "provider":"claude", "baseUrl":url,
                "authScheme":"x-api-key", "name":"Work", "apiKey":"fixture-secret-value",
                "models":["one","two","one"], "expectedRevision":empty["apiArchiveRevision"]
            }),
        )
        .await?;
    let id = &saved["accounts"][0]["id"];
    let revision = &saved["apiArchiveRevision"];
    let edit = json!({"action":"accounts","operation":"edit","provider":"claude","id":id,"expectedRevision":revision});
    let editor = console.action("desktopSessions", edit.clone()).await?;
    assert_eq!(
        editor["api"],
        json!({"baseUrl":url,"authScheme":"x-api-key","models":["one","two"],"hasKey":true})
    );
    let draft = json!({"action":"accounts","operation":"models-draft","provider":"claude","id":id,
        "expectedRevision":revision,"baseUrl":url,"authScheme":"x-api-key","apiKey":""});
    for (key, value) in [
        ("baseUrl", format!("{url}/other")),
        ("authScheme", "bearer".into()),
        ("provider", "deepseek".into()),
    ] {
        let mut invalid = draft.clone();
        invalid[key] = json!(value);
        assert!(console.action("desktopSessions", invalid).await.is_err());
    }
    assert!(requests.is_empty());
    let result = console.action("desktopSessions", draft).await?;
    let headers = requests.try_recv()?.to_ascii_lowercase();
    assert!(headers.starts_with("get /v1/models http/"));
    assert!(headers.contains("x-api-key: fixture-secret-value"));
    assert!(headers.contains("anthropic-version: 2023-06-01"));
    assert!(!headers.contains("authorization:"));
    assert!(requests.is_empty());
    assert_eq!(result, json!({"models":["route/model"]}));
    assert_eq!(console.action("desktopSessions", list).await?, saved);
    let updated = console.action("desktopSessions",json!({
        "action":"accounts", "operation":"save-api", "provider":"claude", "baseUrl":url, "id":id,
        "authScheme":"x-api-key", "name":"Renamed", "apiKey":"", "models":["two"], "expectedRevision":revision
    })).await?;
    assert_eq!(updated["accounts"][0]["name"], "Renamed");
    assert!(console.action("desktopSessions", edit).await.is_err());
    for operation in ["switch", "import-current", "remove"] {
        let result = console
            .action(
                "desktopSessions",
                json!({"operation":operation, "action":"accounts", "provider":"claude", "id":id,
            "expectedRevision":updated["apiArchiveRevision"]}),
            )
            .await;
        if operation == "remove" {
            assert_eq!(result?["accounts"], json!([]));
        } else {
            assert!(result.is_err());
        }
    }
    Ok(())
}
