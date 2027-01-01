//! Opt-in integration with a separate, signed copy of the registered Windows App.
use super::*;
use crate::desktop::codex_hosted::Registry;
use anyhow::{Context, Result, ensure};
use bridge_codex::app_server::Incoming;
use bridge_codex::hosted::windows::{
    HostedComponent, HostedEndpoint, ordinary_status, prepare_ordinary, register_ordinary,
    verify_ordinary_stopped,
};
use bridge_platform::{
    CodexDesktopApplication, CodexLaunchEnvironment, CodexLaunchValue, CodexQuitOutcome,
    HostedFiles, HostedRecord, ProcessSnapshot, request_codex_normal_quit_checked,
    wait_for_exact_process_exit,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

fn digest(path: &Path) -> Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hasher)?;
    Ok(hasher.finalize().into())
}

fn isolated_copy() -> Result<CodexDesktopApplication> {
    let image = PathBuf::from(env::var_os("CMB_TEST_CODEX_APP_COPY").context("App copy required")?);
    let copy = CodexDesktopApplication::open(&image)?;
    let native = bridge_platform::registered_codex_runtime().context("registered CLI missing")?;
    let source = native
        .parent()
        .and_then(Path::parent)
        .context("invalid package layout")?;
    let target = copy.application().parent().context("invalid copy layout")?;
    ensure!(
        source != target && copy.completely_stopped()?,
        "use an idle, separate App copy"
    );
    for relative in [
        Path::new("ChatGPT.exe"),
        Path::new("resources/codex.exe"),
        Path::new("resources/app.asar"),
    ] {
        ensure!(
            digest(&source.join(relative))? == digest(&target.join(relative))?,
            "App copy changed"
        );
    }
    ensure!(copy.application() == target.join("ChatGPT.exe"));
    copy.verify()?;
    Ok(copy)
}

async fn wait_for_workbench(app: &ProcessSnapshot) -> Result<()> {
    let system = PathBuf::from(env::var_os("SystemRoot").context("Windows root missing")?);
    let script = concat!(
        include_str!("../../../../../tools/src/bin/windows_codex/onboarding.ps1"),
        "\n",
        include_str!("workbench.ps1"),
    );
    let mut observer = Command::new(system.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
    observer
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("CMB_TEST_OWNER", serde_json::to_string(app)?)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(Duration::from_secs(75), observer.output())
        .await
        .context("isolated App UI Automation timed out")??;
    ensure!(
        output.status.success(),
        "App workbench not ready: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

async fn exercise_tauri(
    home: &Path,
    app: &mut tokio::process::Child,
    endpoint: &HostedEndpoint,
    model: &IsolatedModel,
) -> Result<Uuid> {
    let console = Console::new(Directory::open(home.join("bridge"))?, home.to_owned())?;
    let accounts = console
        .action("accounts", json!({"action":"list","entry":"desktop"}))
        .await?;
    ensure!(accounts["current"]["kind"] == "external");
    ensure!(accounts["desktopRuntime"]["launchRegistration"]["state"] == "ready");
    let create = json!({"id":Uuid::new_v4()});
    let created = console.action("codexSessionCreate", create.clone()).await?;
    ensure!(created["provider"] == "bridge_api" && created["replayed"] == false);
    let thread = Uuid::parse_str(created["thread"].as_str().context("thread missing")?)?;
    let receipt = console.action("codexSessionCreate", create).await?;
    ensure!(receipt["replayed"] == true && receipt["thread"] == created["thread"]);
    let attach = json!({"thread":thread,"activate":true});
    let connected = console.action("codexSessionResume", attach.clone()).await?;
    ensure!(
        connected["connected"] == true
            && connected["source"] == "desktop"
            && connected["resumed"] == false
    );
    exercise_stop(&console, thread, model, app, home).await?;
    eprintln!("Verified Tauri account scope, one creation, attachment, send and interrupt");

    let observer = endpoint.connect(Duration::from_secs(10)).await?;
    let mut events = observer.subscribe();
    let sent = console
        .action(
            "codexSessionSend",
            json!({
                "thread":thread, "id":Uuid::new_v4(), "text":"Isolated approval"
            }),
        )
        .await?;
    ensure!(
        sent["status"] == "accepted",
        "Approval submission: {}, observer connected={}, model calls={}, App exited={}, writer live={}, endpoint valid={}",
        sent["status"],
        observer.is_connected(),
        model.calls.load(Ordering::SeqCst),
        app.try_wait()?.is_some(),
        endpoint.processes().verify().is_ok(),
        endpoint.verify().is_ok()
    );
    let id = timeout(Duration::from_secs(20), async {
        loop {
            let Incoming::Message { generation, value } = events.recv().await? else {
                anyhow::bail!("App writer disconnected during approval");
            };
            ensure!(generation == observer.generation());
            if value["method"] == "item/commandExecution/requestApproval" {
                ensure!(value["params"]["threadId"] == thread.to_string());
                return Ok::<_, anyhow::Error>(value["id"].clone());
            }
        }
    })
    .await
    .context("App writer did not request command approval")??;
    let detached = console
        .action("codexSessionDetach", json!({"thread":thread}))
        .await?;
    ensure!(detached["detached"] == true);
    let attached = console.action("codexSessionResume", attach).await?;
    ensure!(attached["connected"] == true && attached["resumed"] == false);
    verify_approval(&console, home, thread, "bridge", id, false).await?;
    ensure!(model.calls.load(Ordering::SeqCst) == 2);
    exercise_archive(&console, &created["thread"]).await?;
    console
        .action("codexSessionDetach", json!({"thread":thread}))
        .await?;
    observer.close().await;
    endpoint.verify()?;
    eprintln!("Verified live approval across reconnect, cancellation and duplicate rejection");
    Ok(thread)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run alone with a signed CMB_TEST_CODEX_APP_COPY and unpacked CMB_TEST_HOSTED_DESKTOP; redirects this process HKCU"]
async fn official_app_connects_to_its_bundled_writer() -> Result<()> {
    let application = isolated_copy()?;
    let desktop =
        PathBuf::from(env::var_os("CMB_TEST_HOSTED_DESKTOP").context("package required")?);
    let component = HostedComponent::for_desktop(&desktop)?;
    let scratch = tempfile::tempdir()?;
    let profile_path = scratch.path().to_owned();
    if env::var_os("CMB_TEST_KEEP_PROFILE").is_some() {
        eprintln!("Isolated acceptance profile: {}", profile_path.display());
        let _ = scratch.keep();
    }
    let profile = profile_path.as_path();
    let home = profile.join(".codex");
    let ui = profile.join("electron");
    let roaming = profile.join("roaming");
    let local = profile.join("local");
    for path in [&home, &ui, &roaming, &local] {
        fs::create_dir(path)?;
    }
    let model = isolated_model(&home).await?;
    let auth = fs::read(home.join("auth.json"))?;
    let _registry = Registry::isolated()?;
    ensure!(CodexLaunchEnvironment::open()?.capture()?.is_none());
    let adapter = prepare_ordinary(
        &home,
        application.application(),
        application.native(),
        component.path(),
        &env::current_exe()?,
    )?;
    register_ordinary(&home)?;
    let files = HostedFiles::open(&home, false)?.context("Hosted directory missing")?;
    let mut command = Command::new(application.application());
    command.env_clear();
    for key in ["SystemRoot", "WINDIR", "ComSpec", "PATHEXT", "SystemDrive"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    let system = PathBuf::from(env::var_os("SystemRoot").context("Windows root missing")?);
    command
        .current_dir(application.application().parent().unwrap())
        .arg(format!("--user-data-dir={}", ui.display()))
        .args([
            "--disable-background-networking",
            "--proxy-server=http://127.0.0.1:1",
            // Keep the isolated first-run renderer active behind other windows.
            "--disable-backgrounding-occluded-windows",
            "--disable-renderer-backgrounding",
            "--disable-features=CalculateNativeWinOcclusion",
            "--force-renderer-accessibility",
            "--lang=en-US",
        ])
        .env("PATH", system.join("System32"))
        .env("USERPROFILE", profile)
        .env("HOME", profile)
        .env("LOCALAPPDATA", &local)
        .env("APPDATA", &roaming)
        .env("TEMP", profile)
        .env("TMP", profile)
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("CODEX_HOME", &home)
        .env("CODEX_SQLITE_HOME", &home)
        .env("CODEX_ELECTRON_USER_DATA_PATH", &ui)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(fs::File::create(
            profile.join("app-stderr.log"),
        )?))
        .kill_on_drop(true);
    let mut prior = None;
    let mut thread_id = None;
    for restart in [false, true] {
        ensure!(ordinary_status(&home)?.registered);
        ensure!(
            CodexLaunchEnvironment::open()?.capture()?
                == Some(CodexLaunchValue::for_path(&adapter)?)
        );
        // The App can end its utility before it sees EOF. A normal second
        // launch must supersede the dead record without another preparation.
        verify_ordinary_stopped(&home)?;
        let previous = files.read(HostedRecord::Active)?;
        let mut app = command.env("CODEX_CLI_PATH", &adapter).spawn()?;
        let pid = app.id().context("App PID unavailable")?;
        eprintln!("Isolated official App started with PID {pid}");
        let endpoint = timeout(Duration::from_secs(65), async {
            loop {
                if let Some(status) = app.try_wait()? {
                    anyhow::bail!("App exited before handshake: {status}");
                }
                if files.read(HostedRecord::Active)? != previous
                    && let Some(endpoint) = HostedEndpoint::discover(&home)?
                {
                    return Ok::<_, anyhow::Error>(endpoint);
                }
                sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .context("App did not initialize Hosted control")??;
        let chain = endpoint.processes();
        ensure!(prior != Some(endpoint.identity().generation));
        prior = Some(endpoint.identity().generation);
        ensure!(
            chain.app.process.pid == pid
                && chain.app.process.image_path.canonicalize()? == application.application()
        );
        ensure!(chain.native.process.image_path.canonicalize()? == application.native());
        ensure!(chain.adapter.process.image_path.canonicalize()? == adapter.canonicalize()?);
        ensure!(
            fs::read_dir(&ui)?.next().is_some(),
            "isolated Electron data missing"
        );
        let limit = Duration::from_secs(10);
        for _ in 0..2 {
            let client = endpoint.connect(limit).await?;
            let threads = client
                .request(
                    client.generation(),
                    "thread/list",
                    json!({"limit":1}),
                    limit,
                    None,
                )
                .await?;
            if let Some(thread) = thread_id {
                ensure!(
                    threads["data"][0]["id"] == json!(thread),
                    "created thread missing on cold restart"
                );
            } else {
                ensure!(
                    threads["data"] == json!([]),
                    "expected an empty isolated home"
                );
            }
            client.close().await;
            endpoint.verify()?;
        }
        eprintln!(
            "Verified App, adapter, native diagnostics and two independent read-only connections"
        );
        wait_for_workbench(&chain.app.process).await?;
        eprintln!("Verified official workbench File menu");
        let observer = endpoint.connect(limit).await?;
        if restart {
            let console = Console::new(Directory::open(home.join("bridge"))?, home.clone())?;
            let released = console
                .action(
                    "accounts",
                    json!({
                        "action":"releaseDesktopRuntime","entry":"desktop","confirmed":true
                    }),
                )
                .await?;
            ensure!(released["desktopRuntime"]["disabled"] == true);
            ensure!(CodexLaunchEnvironment::open()?.capture()?.is_none());
            timeout(limit, async {
                while observer.is_connected() || endpoint.record_path().try_exists()? {
                    sleep(Duration::from_millis(50)).await;
                }
                Ok::<_, anyhow::Error>(())
            })
            .await
            .context("account release retained private control")??;
            ensure!(endpoint.connect(limit).await.is_err());
            chain.verify()?;
            eprintln!(
                "Verified registered cold restart, account release and original writer survival"
            );
        } else {
            thread_id = Some(exercise_tauri(&home, &mut app, &endpoint, &model).await?);
        }
        let result = request_codex_normal_quit_checked(&chain.app.process, || {
            if restart {
                chain.verify().map_err(|e| e.to_string())
            } else {
                endpoint.verify().map_err(|e| e.to_string())
            }
        });
        ensure!(
            matches!(result, CodexQuitOutcome::OutcomeUnknown { .. }),
            "App quit unavailable: {result:?}"
        );
        ensure!(
            timeout(Duration::from_secs(20), app.wait())
                .await??
                .success()
        );
        for process in [&chain.app, &chain.adapter, &chain.native]
            .into_iter()
            .chain(chain.host.iter())
        {
            ensure!(
                wait_for_exact_process_exit(&process.process, limit)?,
                "original App process generation still running"
            );
        }
        timeout(limit, async {
            while !application.completely_stopped()? || observer.is_connected() {
                sleep(Duration::from_millis(150)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("App processes or live connection still present")??;
        ensure!(endpoint.verify().is_err() && endpoint.connect(limit).await.is_err());
        verify_ordinary_stopped(&home)?;
        let stale = endpoint.record_path().try_exists()?;
        ensure!(!restart || !stale);
        ensure!(fs::read(home.join("auth.json"))? == auth);
        eprintln!("Verified normal menu exit and revoked connections (stale record: {stale})");
    }
    Ok(())
}
