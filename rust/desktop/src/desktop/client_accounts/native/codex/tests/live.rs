use super::*;
use crate::desktop::tests::windows_provider_catalogs::control_daemon;
use bridge_codex::LocalRuntime;

pub(in super::super) fn pause_after_login(home: &Path) -> bool {
    home.join("fixture-interrupt-after-login").is_file()
}

fn state_for<'a>(state: &'a Value, name: &str) -> Result<&'a Value> {
    state["accounts"]
        .as_array()
        .context("missing rows")?
        .iter()
        .find(|row| row["name"] == name)
        .context("missing fixture row")
}

fn switch(state: &Value, name: &str) -> Result<Value> {
    let mut request = select(state, 0);
    request["id"] = state_for(state, name)?["id"].clone();
    Ok(request)
}

fn drain_switch(state: &Value, name: &str) -> Result<Value> {
    ensure!(
        state_for(state, name)?["nativeDrainTarget"] == true,
        "missing drain confirmation for {name}, blocked: {:?}",
        state["nativeSwitchBlocker"]
    );
    let mut request = switch(state, name)?;
    request["drainConfirmed"] = json!(true);
    Ok(request)
}

#[tokio::test]
#[ignore = "run this binary directly with a packaged Windows Codex CLI on PATH"]
async fn isolated_shared_daemon_drain() -> Result<()> {
    let tmp = tempfile::Builder::new().prefix("cd").tempdir()?;
    let root = tmp.path();
    fixture(root)?;
    saved_fixture(root)?;
    let home = root.join("codex");
    let executable = LocalRuntime::discover(&home)?.executable().to_owned();
    let control = |action| control_daemon(&home, &executable, action);
    control("stop")?;
    fs::write(
        home.join("app-server-daemon/settings.json"),
        br#"{"remoteControlEnabled":false,"updater":{"autoUpdateEnabled":false}}"#,
    )?;
    let mut console = open(root)?;
    console.native_accounts.other_codex_stopped = |pids| Ok(pids[0] != 0 && pids[0] != pids[1]);
    add(&console, "first").await?;
    add(&console, "other").await?;
    let before = Snapshot::read(&home)?.stamp;
    let checked = async {
        control("start")?;
        let runtime = LocalRuntime::discover(&home)?;
        let owner = runtime.managed_daemon()?;
        ensure!(
            bridge_codex::accounts::supports_drain(&home, &owner),
            "daemon did not offer a shutdown endpoint"
        );
        let state = list(&console).await?;
        ensure!(state_for(&state, "Saved API")?["nativeLiveTarget"].is_null());
        ensure!(
            console
                .action("accounts", switch(&state, "Saved API")?)
                .await
                .is_err(),
            "first selection requires explicit exit confirmation"
        );
        ensure!(console.native_accounts.pending()?.is_none());
        let request = drain_switch(&list(&console).await?, "Saved API")?;
        let lock = fs::File::options()
            .write(true)
            .open(home.join("app-server-daemon/daemon.lock"))?;
        lock.try_lock()?;
        let locked = console
            .action("accounts", request.clone())
            .await
            .unwrap_err();
        ensure!(
            locked.to_string().contains("正在维护"),
            "unexpected lock failure: {locked:#}"
        );
        drop(lock);
        ensure!(console.action("accounts", request).await.is_err());
        ensure!(console.native_accounts.pending()?.is_none());
        ensure!(runtime.managed_daemon()? == owner && Snapshot::read(&home)?.stamp == before);
        let pending = home.join("fixture-interrupt-after-drain");
        fs::write(&pending, b"pause")?;
        let request = drain_switch(&list(&console).await?, "Saved API")?;
        let result = console.action("accounts", request.clone()).await;
        let error = result.err().context("missing drain interruption")?;
        ensure!(
            console.native_accounts.pending()?.is_some(),
            "missing receipt: {error:#}"
        );
        ensure!(
            !runtime.daemon_socket_exists(),
            "original daemon still present: {error:#}"
        );
        ensure!(Snapshot::read(&home)?.stamp == before);
        let recorded = bridge_platform::CodexMaintenance::acquire(&home, &owner)
            .err()
            .context("missing shutdown receipt")?;
        ensure!(recorded.to_string().contains("已请求退出"));
        fs::remove_file(pending)?;
        let mut reopened = open(root)?;
        reopened.native_accounts.other_codex_stopped = console.native_accounts.other_codex_stopped;
        ensure!(reopened.action("accounts", request).await.is_err());
        let pending = list(&reopened).await?;
        ensure!(pending["switch"]["phase"] == "interrupted");
        reopened.action("accounts", recover(&pending)).await?;
        ensure!(reopened.native_accounts.pending()?.is_none());
        ensure!(Snapshot::read(&home)?.stamp == before);
        control("start")?;
        ensure!(runtime.managed_daemon()? != owner);
        for (name, expected_key) in [
            ("Saved API", Some("test-only-saved")),
            ("other", Some("test-only-other")),
            ("Saved ChatGPT", None),
            ("Saved API", Some("test-only-saved")),
        ] {
            let state = list(&reopened).await?;
            let request = drain_switch(&state, name)?;
            let changed = reopened
                .action("accounts", request.clone())
                .await
                .with_context(|| format!("switch to {name}"))?;
            ensure!(changed["activeId"] == request["id"] && !runtime.daemon_socket_exists());
            ensure!(reopened.action("accounts", request).await.is_err());
            let snapshot = Snapshot::read(&home)?;
            if let Some(key) = expected_key {
                ensure!(snapshot.image.api_key()?.as_str() == key);
            } else {
                ensure!(snapshot.image.chatgpt_access()?.as_str() == "test-only-access");
            }
            control("start")?;
        }
        let request = drain_switch(&list(&reopened).await?, "原生接入")?;
        reopened.action("accounts", request).await?;
        ensure!(
            fs::read_to_string(home.join("config.toml"))? == CONFIG
                && fs::read(home.join("auth.json"))? == AUTH
        );
        ensure!(!runtime.daemon_socket_exists());
        fs::remove_file(home.join("auth.json"))?;
        control("start")?;
        let state = list(&reopened).await?;
        let request = drain_switch(&state, "Saved API")?;
        let switched = reopened.action("accounts", request.clone()).await?;
        ensure!(switched["activeId"] == request["id"] && !runtime.daemon_socket_exists());
        let restore = switch(&list(&reopened).await?, "原生接入")?;
        reopened.action("accounts", restore).await?;
        ensure!(!home.join("auth.json").exists());
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let stopped = control("stop");
    checked?;
    stopped
}

#[tokio::test]
#[ignore = "run this binary directly with a packaged Windows Codex CLI on PATH"]
async fn isolated_live_api_rotation() -> Result<()> {
    let tmp = tempfile::Builder::new().prefix("ca").tempdir()?;
    let root = tmp.path();
    fixture(root)?;
    saved_fixture(root)?;
    let home = root.join("codex");
    let executable = LocalRuntime::discover(&home)?.executable().to_owned();
    let control = |action| control_daemon(&home, &executable, action);
    control("stop")?;
    fs::write(
        home.join("app-server-daemon/settings.json"),
        br#"{"remoteControlEnabled":false,"updater":{"autoUpdateEnabled":false}}"#,
    )?;
    let mut console = open(root)?;
    // Ignore unrelated clients on the developer machine, but verify the real
    // managed socket, process, private files, idle inventory and auth cache.
    console.native_accounts.other_codex_stopped = |pids| Ok(pids[0] != 0 && pids[0] != pids[1]);
    let first = add(&console, "first").await?;
    console.action("accounts", switch(&first, "first")?).await?;
    add(&console, "other").await?;
    let config = fs::read(home.join("config.toml"))?;
    let before = fs::read(home.join("auth.json"))?;
    let checked = async {
        control("start")?;
        let runtime = LocalRuntime::discover(&home)?;
        let owner = runtime.managed_daemon()?;
        let state = list(&console).await?;
        ensure!(
            state["nativeLiveApi"] == true,
            "live view blocked: {:?}",
            state["nativeSwitchBlocker"]
        );
        ensure!(state_for(&state, "Saved API")?["nativeLiveTarget"] == true);
        ensure!(state_for(&state, "first")?["nativeSelected"] == true);
        for name in ["Saved ChatGPT", "other"] {
            let snapshot = list(&console).await?;
            ensure!(state_for(&snapshot, name)?["nativeLiveTarget"].is_null());
            ensure!(
                console
                    .action("accounts", switch(&snapshot, name)?)
                    .await
                    .is_err()
            );
        }
        let stale = switch(&state, "Saved API")?;
        control("stop")?;
        control("start")?;
        let next = LocalRuntime::discover(&home)?.managed_daemon()?;
        ensure!(owner != next);
        ensure!(console.action("accounts", stale).await.is_err());
        let snapshot = list(&console).await?;
        let thread = Uuid::new_v4();
        ensure!(console.receipts.reserve_resume(thread)?);
        ensure!(
            console
                .action("accounts", switch(&snapshot, "Saved API")?)
                .await
                .is_err()
        );
        console.receipts.finish_resume(thread, true)?;
        ensure!(
            fs::read(home.join("auth.json"))? == before
                && console.native_accounts.pending()?.is_none()
        );
        let request = switch(&list(&console).await?, "Saved API")?;
        let changed = console.action("accounts", request.clone()).await?;
        ensure!(state_for(&changed, "Saved API")?["nativeSelected"] == true);
        ensure!(console.action("accounts", request).await.is_err());
        ensure!(Snapshot::read(&home)?.image.api_key()?.as_str() == "test-only-saved");
        let marker = home.join("fixture-interrupt-after-login");
        fs::write(&marker, b"pause")?;
        let request = switch(&changed, "first")?;
        ensure!(console.action("accounts", request.clone()).await.is_err());
        fs::remove_file(marker)?;
        let updated = Snapshot::read(&home)?;
        ensure!(updated.image.api_key()?.as_str() == "test-only-first");
        ensure!(console.action("accounts", request).await.is_err());
        let mut reopened = open(root)?;
        reopened.native_accounts.other_codex_stopped = console.native_accounts.other_codex_stopped;
        let pending = list(&reopened).await?;
        ensure!(pending["switch"]["phase"] == "interrupted");
        let done = reopened.action("accounts", recover(&pending)).await?;
        ensure!(state_for(&done, "first")?["nativeSelected"] == true);
        ensure!(reopened.native_accounts.pending()?.is_none());
        ensure!(Snapshot::read(&home)?.stamp == updated.stamp);
        ensure!(fs::read(home.join("config.toml"))? == config);
        ensure!(LocalRuntime::discover(&home)?.managed_daemon()? == next);
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let stopped = control("stop");
    checked?;
    stopped?;
    Ok(())
}
