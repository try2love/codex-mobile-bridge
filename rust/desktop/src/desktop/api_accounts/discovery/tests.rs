use super::*;
use crate::desktop::tests::{serve_models, serve_models_with};
use bridge_storage::Directory;
use std::fs;

async fn list(console: &Console, entry: &str) -> Result<Value> {
    console
        .action("accounts", json!({"action":"list","entry":entry}))
        .await
}

async fn request(
    console: &Console,
    entry: &str,
    revision: &Value,
    mut payload: Value,
) -> Result<Value> {
    payload["entry"] = json!(entry);
    payload["expectedRevision"] = revision.clone();
    console.action("accounts", payload).await
}

fn config(url: &str) -> String {
    format!(
        r#"model = "model-one"
model_provider = "demo"
[model_providers.demo]
base_url = "{url}/v1/"
experimental_bearer_token = "fixture-inline-key"
[profiles.work]
model = "model-two"
"#
    )
}

#[tokio::test]
async fn original_accounts_scans_probes_imports_and_reopens_without_changing_native_files()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("codex");
    fs::create_dir(&home)?;
    let (url, mut calls) = serve_models(r#"{"data":[{"id":"model-two"}]}"#).await?;
    let text = config(&url);
    let auth = br#"{"auth_mode":"chatgpt","tokens":{"access_token":"fake-login"}}"#;
    fs::write(home.join("config.toml"), &text)?;
    fs::write(home.join("auth.json"), auth)?;
    let directory = Directory::open(root.path().join("profile"))?;
    let console = Console::new(directory.clone(), home.clone())?;
    let before = list(&console, "desktop").await?;
    assert_eq!(before["apiArchiveScan"], true);
    assert!(before.get("discovery").is_none());
    let revision = &before["apiArchiveRevision"];
    let scan = request(
        &console,
        "desktop",
        revision,
        json!({"action":"scan","source":""}),
    )
    .await?;
    let rows = scan["discovery"]["candidates"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["name"], "demo / work");
    assert_eq!(rows[1]["model"], "model-two");
    assert!(!scan.to_string().contains("fixture-inline-key"));
    assert!(!scan.to_string().contains("fake-login"));
    assert!(calls.is_empty());
    let id = &rows[1]["id"];
    let probe = json!({"action":"models","candidateId":id});
    let import = json!({"action":"import","candidateId":id,"model":"model-two","name":"Work"});
    for bad in [
        json!({"action":"models","candidateId":id,"baseUrl":url}),
        json!({"action":"import","candidateId":id,"model":"model-two","name":"Work","apiKey":"other"}),
        json!({"action":"models","candidateId":"unknown"}),
        json!({"action":"import","candidateId":id,"model":"bad model","name":"Work"}),
    ] {
        assert!(request(&console, "desktop", revision, bad).await.is_err());
    }
    assert!(calls.is_empty());
    let models = request(&console, "desktop", revision, probe.clone()).await?;
    assert_eq!(models, json!({"models":["model-two"]}));
    let headers = calls.try_recv()?.to_lowercase();
    assert!(headers.starts_with("get /v1/models "));
    assert!(headers.contains("authorization: bearer fixture-inline-key"));
    let saved = request(&console, "desktop", revision, import.clone()).await?;
    assert_ne!(saved["apiArchiveRevision"], *revision);
    assert_eq!(saved["accounts"][0]["name"], "Work");
    assert_eq!(saved["discovery"]["candidates"][1]["imported"], true);
    assert!(!saved.to_string().contains("fixture-inline-key"));
    assert!(
        request(&console, "desktop", revision, import.clone())
            .await
            .is_err()
    );
    assert!(
        request(&console, "desktop", &saved["apiArchiveRevision"], import)
            .await
            .is_err()
    );
    let duplicate = &saved["discovery"]["candidates"][0]["id"];
    assert!(
        request(
            &console,
            "desktop",
            &saved["apiArchiveRevision"],
            json!({
                "action":"import","candidateId":duplicate,"model":"model-two","name":"Other"
            })
        )
        .await
        .is_err()
    );
    let reopened = Console::new(directory, home.clone())?;
    let after = list(&reopened, "desktop").await?;
    assert_eq!(after["accounts"], saved["accounts"]);
    assert_eq!(after["canSwitch"], false);
    assert!(
        request(&reopened, "desktop", revision, probe)
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, text);
    assert_eq!(fs::read(home.join("auth.json"))?, auth);
    assert!(calls.is_empty());
    Ok(())
}

#[tokio::test]
async fn changed_scan_source_discards_model_response_and_blocks_import_and_cross_entry_reads()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("codex");
    let work = root.path().join("work");
    fs::create_dir(&home)?;
    fs::create_dir(&work)?;
    let path = work.join("config.toml");
    let change = path.clone();
    let (url, calls) = serve_models_with(r#"{"data":[{"id":"stale"}]}"#, move || {
        fs::write(&change, "model = 'changed'").unwrap();
    })
    .await?;
    fs::write(&path, config(&url))?;
    let console = Console::new(Directory::open(root.path().join("profile"))?, home.clone())?;
    let desktop = list(&console, "desktop").await?;
    let revision = &desktop["apiArchiveRevision"];
    let external = json!({"action":"scan","source":work});
    let error = request(&console, "desktop", revision, external.clone())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("主窗口确认"));
    let registration = console.action("desktopSessions",json!({
        "action":"client-profiles","operation":"save","family":"codex","kind":"codex-local","label":"Work","home":work
    })).await?;
    let entry = registration["entry"].as_str().unwrap();
    let error = request(&console, "desktop", revision, external.clone())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("已登记"));
    let work_list = list(&console, entry).await?;
    let work_revision = &work_list["apiArchiveRevision"];
    let scan = request(&console, entry, work_revision, external).await?;
    let id = &scan["discovery"]["candidates"][0]["id"];
    let probe = json!({"action":"models","candidateId":id});
    assert!(
        request(&console, "desktop", revision, probe.clone())
            .await
            .is_err()
    );
    assert!(calls.is_empty());
    assert!(
        request(&console, entry, work_revision, probe)
            .await
            .is_err()
    );
    assert_eq!(calls.len(), 1);
    let import = json!({"action":"import","candidateId":id,"name":"Work","model":"model-one"});
    assert!(
        request(&console, entry, work_revision, import.clone())
            .await
            .is_err()
    );
    fs::rename(&path, work.join("old.toml"))?;
    fs::write(&path, config(&url))?;
    assert!(
        request(&console, entry, work_revision, import)
            .await
            .is_err()
    );
    assert_eq!(list(&console, entry).await?["accounts"], json!([]));
    assert_eq!(list(&console, "desktop").await?["accounts"], json!([]));
    fs::hard_link(&path, home.join("config.toml"))?;
    assert!(
        request(
            &console,
            "desktop",
            revision,
            json!({"action":"scan","source":""})
        )
        .await
        .is_err()
    );
    Ok(())
}
