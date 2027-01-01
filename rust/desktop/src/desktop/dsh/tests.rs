use super::*;
use std::{fs, process::Stdio};
use tokio::process::{Child, Command};

async fn launch(root: &Path) -> Result<Child> {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dsh-manual-host.mjs");
    let ready = root.join("ready");
    if ready.try_exists()? {
        fs::remove_file(&ready)?;
    }
    let mut child = Command::new("node")
        .arg(fixture)
        .current_dir(root)
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("start the exported DSH plugin fixture with Node.js")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready.try_exists()? {
        ensure!(
            child.try_wait()?.is_none() && Instant::now() < deadline,
            "plugin startup failed"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Ok(child)
}

async fn stop(mut child: Child) -> Result<()> {
    drop(child.stdin.take());
    ensure!(
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await??
            .success()
    );
    Ok(())
}

async fn execute(console: &Console, request: Value) -> Result<Value> {
    console.action("desktopSessions", request).await
}

fn bind(preview: &Value) -> Value {
    json!({"action":"bind-deepseek-plugin", "ticket":preview["ticket"],
        "instanceId":preview["instanceId"],"file":preview["file"]})
}

#[tokio::test]
async fn exported_plugin_is_bound_to_one_profile_and_remains_read_only_after_restart() -> Result<()>
{
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    #[cfg(unix)]
    let canonical = root.canonicalize()?;
    #[cfg(unix)]
    let root = canonical.as_path();
    let open = || Console::new(Directory::open(root.join("bridge"))?, root.join("codex"));
    let console = open()?;
    let unbound = execute(&console, json!({"action":"status"})).await?;
    assert_eq!(
        unbound["deepseekPlugin"],
        json!({"state":"unbound","available":bridge_dsh_package::VERSION})
    );
    let export = json!({"action":"export-deepseek-plugin","destination":root});
    assert!(execute(&console, export.clone()).await.is_err());
    console.dsh.select("dsh-export", root).await?;
    let bundle = execute(&console, export.clone()).await?;
    assert!(execute(&console, export).await.is_err());
    ensure!(
        Command::new("tar")
            .current_dir(root)
            .arg("-xf")
            .arg(bundle["tarPath"].as_str().unwrap())
            .status()
            .await?
            .success()
    );
    let manifest = root.join("package/package.json");
    let bytes = fs::read(&manifest)?;
    let metadata: Value = serde_json::from_slice(&bytes)?;
    assert!(metadata.get("scripts").is_none());
    assert_eq!(
        metadata["dshBridge"],
        json!({"protocol":1,"revision":bridge_dsh_package::REVISION})
    );
    let host = launch(root).await?;
    let home = root.join("home");
    let file = home
        .join("profiles")
        .join("selected")
        .join("codex-mobile-bridge")
        .join("binding.json");
    let credentials = file.with_file_name("connection.json");
    let connection = fs::read(&credentials)?;
    let secret: Value = serde_json::from_slice(&connection)?;
    let scan = json!({"action":"scan-deepseek-plugins","home":home});
    let preview = json!({"action":"preview-deepseek-plugin","file":file});
    let original = fs::read(&file)?;
    for revision in [
        None,
        Some(9),
        Some(11),
        Some(12),
        Some(13),
        Some(14),
        Some(16),
    ] {
        let mut incompatible: Value = serde_json::from_slice(&original)?;
        let mut manifest_copy = metadata.clone();
        if let Some(revision) = revision {
            incompatible["plugin"]["revision"] = json!(revision);
            manifest_copy["dshBridge"]["revision"] = json!(revision);
        } else {
            incompatible.as_object_mut().unwrap().remove("plugin");
        }
        fs::write(&manifest, serde_json::to_vec(&manifest_copy)?)?;
        fs::write(&file, serde_json::to_vec(&incompatible)?)?;
        assert!(console.dsh.select("dsh-binding", &file).await.is_err());
    }
    let mut old_core = metadata.clone();
    old_core["engines"]["dsh"] = json!("0.3.0-rc.4");
    fs::write(&file, &original)?;
    fs::write(&manifest, serde_json::to_vec(&old_core)?)?;
    console.dsh.select("dsh-binding", &file).await?;
    fs::write(&manifest, &bytes)?;
    let mut unrelated: Value = serde_json::from_slice(&original)?;
    unrelated["home"] = json!(root.join("other-home"));
    fs::write(&file, serde_json::to_vec(&unrelated)?)?;
    assert!(console.dsh.select("dsh-binding", &file).await.is_err());
    fs::write(&file, &original)?;
    let alias = root.join("second-link.json");
    fs::hard_link(&credentials, &alias)?;
    assert!(console.dsh.select("dsh-binding", &file).await.is_err());
    fs::remove_file(alias)?;
    assert!(execute(&console, scan.clone()).await.is_err());
    assert!(execute(&console, preview.clone()).await.is_err());
    console.dsh.select("dsh-scan", &home).await?;
    let found = execute(&console, scan.clone()).await?;
    assert_eq!(
        found["candidates"],
        json!([{"file":file,"profile":"selected"}])
    );
    let review = execute(&console, preview.clone()).await?;
    assert_eq!(review["plugin"]["revision"], 15);
    let wrong = bind(&review);
    stop(host).await?;
    let host = launch(root).await?;
    assert!(
        execute(&console, wrong).await.is_err(),
        "approval survived a reload"
    );
    assert!(!console.directory.root().join(FILE).exists());

    console.dsh.select("dsh-binding", &file).await?;
    let request = bind(&execute(&console, preview.clone()).await?);
    let result = execute(&console, request.clone()).await?;
    assert_eq!(result, json!({"bound":true}));
    assert!(execute(&console, request).await.is_err());
    let status = execute(&console, json!({"action":"status"})).await?;
    assert_eq!(status["deepseekPlugin"]["state"], "compatible");
    assert_eq!(status["deepseekPlugin"]["installed"], metadata["version"]);
    let revision = &status["deepseekBinding"]["revision"];
    assert!(revision.is_string());
    let list = json!({"action":"accounts","provider":"deepseek","operation":"list"});
    let read_models = json!({"action":"account","provider":"deepseek","refresh":true});
    let accounts = execute(&console, list.clone()).await?;
    assert_eq!(accounts["readOnly"], true);
    assert_eq!(accounts["activeId"], "deepseek-account");
    assert_eq!(accounts["accounts"][0]["name"], "Selected account");
    let models = execute(&console, read_models.clone()).await?;
    assert_eq!(
        models["cache"]["identity"],
        accounts["modelCatalogIdentity"]
    );
    assert_eq!(
        models["groups"][0]["models"][0]["id"],
        "deepseek-account/fixture"
    );
    for value in [&found, &review, &status, &accounts, &models] {
        let output = value.to_string();
        assert!(
            !output.contains(secret["token"].as_str().unwrap())
                && !output.contains("credentialDigest")
        );
    }
    assert!(
        !fs::read_to_string(console.directory.root().join(FILE))?
            .contains(secret["token"].as_str().unwrap())
    );
    for op in [
        "import-current",
        "save-api",
        "switch",
        "edit",
        "recover",
        "models-draft",
    ] {
        let mut mutation = list.clone();
        mutation["operation"] = json!(op);
        let error = execute(&console, mutation)
            .await
            .expect_err("manual account must be read-only");
        assert_eq!(error.to_string(), READ_ONLY);
    }
    let inventory = execute(&console, json!({"action":"list"})).await?;
    assert_eq!(inventory["deepseekPlugin"], status["deepseekPlugin"]);
    let row = inventory["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "deepseek")
        .unwrap();
    assert_eq!(row["bindingMode"], "manual");
    assert_eq!(row["kind"], "desktop");
    assert_eq!(row["canQuitDesktop"], false);
    assert_eq!(row["selectable"], false);
    stop(host).await?;
    drop(console);
    let console = open()?;
    let saved = fs::read(console.directory.root().join(FILE))?;
    for (version, wire_revision, loaded, expected) in [
        ("0.2.1", 15, "0.2.1", "update"),
        ("0.2.2", 15, "0.2.1", "reload"),
        ("0.2.2", 11, "0.2.2", "incompatible"),
        ("0.2.2", 14, "0.2.2", "incompatible"),
        ("0.2.2+build.1", 15, "0.2.2+build.1", "compatible"),
        ("0.2.10", 15, "0.2.10", "compatible"),
    ] {
        let mut installed = metadata.clone();
        installed["version"] = json!(version);
        installed["dshBridge"]["revision"] = json!(wire_revision);
        fs::write(&manifest, serde_json::to_vec(&installed)?)?;
        let mut binding: Value = serde_json::from_slice(&original)?;
        binding["plugin"]["version"] = json!(loaded);
        fs::write(&file, serde_json::to_vec(&binding)?)?;
        let offline = execute(&console, json!({"action":"status"})).await?;
        assert_eq!(offline["deepseekPlugin"]["state"], expected);
        assert_eq!(offline["deepseekBinding"]["revision"], *revision);
        if matches!(expected, "incompatible" | "reload") {
            assert!(Pinned::read(&file).is_err());
        }
    }
    assert_eq!(fs::read(console.directory.root().join(FILE))?, saved);
    assert_eq!(fs::read(&credentials)?, connection);
    fs::write(&file, &original)?;
    fs::write(&manifest, &bytes)?;
    let offline = execute(&console, list.clone()).await?;
    assert_eq!(offline["readOnly"], true);
    assert_eq!(offline["accounts"], json!([]));
    assert!(require_native(&console.directory).is_err());
    console.dsh.select("dsh-scan", &home).await?;
    assert_eq!(execute(&console, scan).await?, found);
    let host = launch(root).await?;
    let mut reloaded = execute(&console, list.clone()).await?;
    assert_ne!(
        reloaded["modelCatalogIdentity"],
        accounts["modelCatalogIdentity"]
    );
    reloaded["modelCatalogIdentity"] = accounts["modelCatalogIdentity"].clone();
    assert_eq!(reloaded, accounts);
    let mut changed = secret.clone();
    changed["token"] = json!("b".repeat(64));
    fs::write(&credentials, serde_json::to_vec(&changed)?)?;
    let mismatch = execute(&console, json!({"action":"status"})).await?;
    assert_eq!(mismatch["deepseekPlugin"]["state"], "unverified");
    assert!(mismatch["deepseekPlugin"].get("installed").is_none());
    assert!(execute(&console, read_models).await.is_err());
    assert_eq!(execute(&console, list).await?["accounts"], json!([]));
    fs::write(&credentials, &connection)?;
    let unbind = json!({"action":"unbind-deepseek-plugin","revision":revision});
    let mut stale = unbind.clone();
    stale["revision"] = json!(Uuid::new_v4());
    assert!(execute(&console, stale).await.is_err());
    assert_eq!(
        execute(&console, unbind.clone()).await?,
        json!({"bound":false})
    );
    assert!(execute(&console, unbind).await.is_err());
    require_native(&console.directory)?;
    assert!(file.exists() && fs::read(&credentials)? == connection);
    stop(host).await
}
