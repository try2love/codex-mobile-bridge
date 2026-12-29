use super::*;
use bridge_storage::Directory;
use std::{fs, net::TcpStream};

fn profiles(root: &Path) -> Result<ClientProfiles> {
    Ok(ClientProfiles {
        directory: Directory::open(root.join("bridge"))?,
        default_home: root.join("codex"),
        legacy: None,
        wsl_supported: false,
    })
}

fn gate() -> OwnedMutexGuard<()> {
    Arc::new(Mutex::new(())).try_lock_owned().unwrap()
}

#[test]
fn announced_url_requires_a_single_local_root_and_token() {
    let token = "sample_token-0123456789";
    let valid = format!("dsh web: http://127.0.0.1:49876/?token={token}");
    assert_eq!(entry(&valid).unwrap().0, 49876);
    for invalid in [
        valid.replace("127.0.0.1", "127.0.0.1@example.org"),
        valid.replace("49876", "0"),
        valid.replace("/?", "/redirect?"),
        valid.replace(token, "short"),
        format!("{valid}&token={token}"),
        format!("other: {valid}"),
        format!("{valid}#ref"),
    ] {
        assert!(entry(&invalid).is_none());
    }
}

#[tokio::test]
async fn launch_rechecks_the_executable_and_private_home_after_review() -> Result<()> {
    let root = tempfile::tempdir()?;
    let profiles = profiles(root.path())?;
    let program = root.path().join("dsh.exe");
    fs::write(&program, "placeholder")?;
    let home = profiles.directory.root().join("harness-home");
    let config = HarnessConfig {
        executable: program.display().to_string(),
        workspace: root.path().display().to_string(),
        home: home.display().to_string(),
    };
    let store = HarnessConfigStore::new(&profiles.directory);
    store.save(config.clone())?;
    let review = Snapshot::read(&profiles)?;
    fs::write(&program, "changed")?;
    assert!(review.launch(&profiles).is_err());
    assert!(!home.exists());
    let review = Snapshot::read(&profiles)?;
    fs::create_dir(&home)?;
    assert!(review.launch(&profiles).is_err());
    for path in [
        profiles.default_home.clone(),
        profiles.directory.root().to_owned(),
        root.path().join(".dsh"),
    ] {
        store.save(HarnessConfig {
            home: path.display().to_string(),
            ..config.clone()
        })?;
        assert!(Snapshot::read(&profiles).is_err());
    }
    let panel = Panel::default();
    for command in [
        json!({"action":"start", "ticket":Uuid::new_v4(),"executable":program}),
        json!({"action":"open","ownerId":Uuid::new_v4()}),
        json!({"action":"stop","ownerId":Uuid::new_v4()}),
    ] {
        assert!(
            panel
                .action(profiles.clone(), None, command, gate())
                .await
                .is_err()
        );
    }
    Ok(())
}

async fn native(app: &AppHandle) -> Result<()> {
    let root = tempfile::tempdir()?;
    let profiles = profiles(root.path())?;
    let panel = Panel::default();
    let request = |body| panel.action(profiles.clone(), Some(app.clone()), body, gate());
    let detected = request(json!({"action":"detect"})).await?;
    let executable = detected["detected"]
        .as_str()
        .context("install dsh for Windows first")?;
    let project = root.path().join("workspace");
    fs::create_dir(&project)?;
    let home = profiles.directory.root().join("harness-home");
    let save =
        json!({"action":"save","config":{"executable":executable,"home":home,"workspace":project}});
    let saved = request(save.clone()).await?;
    ensure!(
        saved["startTicket"].is_string(),
        "no approved launch available"
    );
    for cycle in 0..2 {
        let status = request(json!({"action":"status"})).await?;
        let mut state = panel.0.lock().await;
        let review = state.review.take().context("missing launch review")?;
        ensure!(status["startTicket"] == json!(review.id));
        // Exercise the same confirmed launch without prompting on the test desktop.
        let started = panel
            .start(
                &mut state,
                profiles.clone(),
                review,
                Some(app.clone()),
                gate(),
            )
            .await?;
        let instance = state.active.as_ref().context(GONE)?;
        let port = instance.port;
        let owner = instance.id;
        let label = instance.label();
        let reply = started.to_string();
        ensure!(
            !reply.contains(instance.cookie.value())
                && !reply.contains("token=")
                && !reply.contains("dsh-auth-")
        );
        drop(state);
        ensure!(started["running"] == true && started["ownerId"] == json!(owner));
        ensure!(request(save.clone()).await.is_err());
        ensure!(
            request(json!({"action":"start", "ticket":status["startTicket"]}))
                .await
                .is_err()
        );
        ensure!(
            request(json!({"action":"stop", "ownerId":Uuid::new_v4(),"tasksConfirmed":true}))
                .await
                .is_err()
        );
        let external = Panel::default();
        let observed = external
            .action(profiles.clone(), None, json!({"action":"status"}), gate())
            .await?;
        ensure!(observed["running"] == true && observed["ownerId"].is_null());
        ensure!(
            external
                .action(
                    profiles.clone(),
                    None,
                    json!({"action":"stop","ownerId":owner,"tasksConfirmed":true}),
                    gate()
                )
                .await
                .is_err()
        );
        let url = format!("http://127.0.0.1:{port}/");
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(url)
            .send()
            .await?;
        ensure!(
            response.status() == 401,
            "anonymous Web root must require login"
        );
        if cycle == 0 {
            let open = json!({"action":"open","ownerId":owner});
            request(open.clone()).await?;
            request(open).await?;
            let window = app
                .get_webview_window(&label)
                .context("missing Harness WebView")?;
            let mut rendered = false;
            for _ in 0..80 {
                tokio::time::sleep(Duration::from_millis(250)).await;
                window.eval("if(window.__DSH_BOOT__ && document.body.innerText.trim().length > 10) location.hash='rendered'")?;
                let address = window.url()?;
                ensure!(address.query().is_none());
                if address.fragment() == Some("rendered") {
                    rendered = true;
                    break;
                }
            }
            ensure!(rendered, "authenticated Harness UI did not render");
            ensure!(
                request(json!({"action":"stop","ownerId":owner}))
                    .await
                    .is_err()
            );
            let web_data = panel
                .0
                .lock()
                .await
                .active
                .as_ref()
                .context(GONE)?
                .profile
                .as_ref()
                .context("missing WebView profile")?
                .path()
                .to_owned();
            drop(window);
            let stopped =
                request(json!({"action":"stop","ownerId":owner,"tasksConfirmed":true})).await?;
            ensure!(!web_data.try_exists()?, "temporary WebView data retained");
            ensure!(stopped["state"] == "stopped" && stopped["ownerId"].is_null());
        } else {
            panel.shutdown().await?;
        }
        ensure!(TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "requires installed dsh, WebView2 and an interactive Windows desktop"]
fn native_harness_web() -> Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut context = crate::desktop::desktop_context();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .any_thread()
        .setup(move |app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let result = tokio::time::timeout(Duration::from_secs(300), native(&handle)).await;
                let _ = tx.send(result);
                handle.exit(0);
            });
            Ok(())
        })
        .build(context)?;
    app.run_return(|_, event| {
        if let tauri::RunEvent::ExitRequested {
            api, code: None, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    rx.recv()??
}
