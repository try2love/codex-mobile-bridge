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

#[test]
fn legacy_plugin_accepts_only_the_original_development_manifests() -> Result<()> {
    let package = tempfile::tempdir()?;
    for (name, bytes) in bridge_dsh_package::LEGACY_SOURCES {
        fs::write(package.path().join(name), bytes)?;
    }
    let manifest = package.path().join("package.json");
    let current = fs::read_to_string(&manifest)?.replace("\r\n", "\n");
    let mut original = current.strip_suffix("\n}\n").unwrap().to_owned();
    original.push_str(concat!(
        ",\n  \"scripts\": {\n",
        "    \"test\": \"node --test tests/*.test.mjs\",\n",
        "    \"pack:local\": \"python3 scripts/package.py\"\n",
        "  }\n}\n"
    ));
    for bytes in [&original, &original.replace('\n', "\r\n")] {
        fs::write(&manifest, bytes)?;
        assert_eq!(identity::verify_legacy_package(package.path())?, 12);
        fs::write(
            &manifest,
            bytes.replace(r#""revision": 12"#, r#""revision": 11"#),
        )?;
        assert!(identity::verify_legacy_package(package.path()).is_err());
        fs::write(&manifest, bytes.replace("pack:local", "preinstall"))?;
        assert!(identity::verify_legacy_package(package.path()).is_err());
    }
    fs::write(&manifest, original)?;
    fs::write(package.path().join("index.mjs"), b"// modified")?;
    assert!(identity::verify_legacy_package(package.path()).is_err());
    Ok(())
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
    let mut metadata: Value = serde_json::from_slice(&bytes)?;
    assert!(metadata.get("scripts").is_none());
    identity::verify_legacy_package(&root.join("package"))?;
    metadata["scripts"] = json!({"install":"unexpected"});
    fs::write(&manifest, serde_json::to_vec(&metadata)?)?;
    assert!(identity::verify_legacy_package(&root.join("package")).is_err());
    fs::write(&manifest, bytes)?;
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
    let mut unrelated: Value = serde_json::from_slice(&original)?;
    unrelated["home"] = json!(root.join("other-home"));
    fs::write(&file, serde_json::to_vec(&unrelated)?)?;
    assert!(console.dsh.select("dsh-binding", &file).await.is_err());
    fs::write(&file, original)?;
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
    assert_eq!(review["plugin"]["revision"], 12);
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
    let row = inventory["clients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "deepseek")
        .unwrap();
    assert_eq!(row["bindingMode"], "manual");
    assert_eq!(row["canQuitDesktop"], false);
    assert_eq!(row["selectable"], false);
    stop(host).await?;
    drop(console);
    let console = open()?;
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
