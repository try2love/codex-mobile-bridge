#![cfg(windows)]
use anyhow::{Context, Result, ensure};
use bridge_app::LiveSession;
use bridge_codex::hosted::windows::{HostedEndpoint, prepare};
use bridge_codex::{Codex, LocalRuntime, PendingCodexThread};
use bridge_domain::Source;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::{sleep, timeout},
};

#[test]
#[ignore = "set CMB_TEST_HOSTED_DESKTOP; checks the actual packaged Hosted resource and its identity"]
fn packaged_hosted_component_matches_the_desktop_version_and_current_protocol() -> Result<()> {
    use bridge_codex::hosted::windows::{COMPONENT_PROTOCOL, HostedComponent};
    use std::os::windows::process::CommandExt;
    let desktop =
        PathBuf::from(env::var_os("CMB_TEST_HOSTED_DESKTOP").context("packaged desktop missing")?);
    let component = HostedComponent::for_desktop(&desktop)?;
    let output = std::process::Command::new(component.path())
        .arg("--bridge-hosted-component-info")
        .creation_flags(0x0800_0000)
        .output()?;
    ensure!(output.status.success(), "component identity query failed");
    let info: Value = serde_json::from_slice(&output.stdout)?;
    ensure!(
        info == json!({
            "version":env!("CARGO_PKG_VERSION"),
            "protocol":COMPONENT_PROTOCOL,
            "platform":"windows",
            "architecture":"x86_64"
        }),
        "packaged component identity differs from the Desktop runtime"
    );
    Ok(())
}

async fn write(writer: &mut ChildStdin, value: Value) -> Result<()> {
    writer.write_all(&serde_json::to_vec(&value)?).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}
async fn response(reader: &mut Lines<BufReader<ChildStdout>>, id: Value) -> Result<Value> {
    timeout(Duration::from_secs(15), async {
        loop {
            let line = reader.next_line().await?.context("App stream ended")?;
            let value: Value = serde_json::from_str(&line)?;
            if value.get("method").is_none() && value["id"] == id {
                ensure!(value["error"].is_null(), "native request rejected");
                return Ok(value["result"].clone());
            }
        }
    })
    .await?
}
async fn wait(path: &Path) -> Result<()> {
    // This is App/Bridge fixture coordination, not a native RPC timeout. The
    // desktop consumer also performs the original account and catalog reads.
    timeout(Duration::from_secs(120), async {
        while !path.try_exists()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

async fn initialize_app_writer(
    home: &Path,
) -> Result<(Child, ChildStdin, Lines<BufReader<ChildStdout>>)> {
    let executable = PathBuf::from(env::var_os("CMB_HOSTED_ADAPTER").context("adapter missing")?);
    let mut command = Command::new(executable);
    command
        .args(["app-server", "--listen", "stdio://"])
        .env("CODEX_HOME", home)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(fs::File::create(
            home.join("adapter-errors.log"),
        )?))
        .kill_on_drop(true);
    if env::var_os("CMB_HOSTED_DEFAULT_HOME").is_some() {
        command.env_remove("CODEX_HOME");
    }
    let mut child = command.spawn()?;
    let mut writer = child.stdin.take().context("App stdin missing")?;
    let mut reader = BufReader::new(child.stdout.take().context("App stdout missing")?).lines();
    write(&mut writer, json!({"id":"app-init","method":"initialize","params":{"clientInfo":{"name":"codex_mobile_bridge","version":"1"},"capabilities":{"experimentalApi":true}}})).await?;
    let info = response(&mut reader, json!("app-init")).await?;
    ensure!(
        PathBuf::from(info["codexHome"].as_str().context("home missing")?).canonicalize()?
            == home.canonicalize()?,
        "wrong App home"
    );
    write(&mut writer, json!({"method":"initialized"})).await?;
    Ok((child, writer, reader))
}

async fn start_app_writer(
    home: &Path,
) -> Result<(Child, ChildStdin, Lines<BufReader<ChildStdout>>, String)> {
    let (child, mut writer, mut reader) = initialize_app_writer(home).await?;
    write(&mut writer, json!({"id":7,"method":"thread/start","params":{"cwd":home,"model":"fixture-model","modelProvider":"bridge_api","approvalPolicy":"on-request","sandbox":"read-only"}})).await?;
    let result = response(&mut reader, json!(7)).await?;
    let thread = result["thread"]["id"]
        .as_str()
        .context("thread missing")?
        .to_owned();
    write(&mut writer, json!({"id":"app-name","method":"thread/name/set","params":{"threadId":thread,"name":"Isolated Hosted thread"}})).await?;
    response(&mut reader, json!("app-name")).await?;
    Ok((child, writer, reader, thread))
}

async fn exercise_app_approvals(
    home: &Path,
    thread: &str,
    writer: &mut ChildStdin,
    reader: &mut Lines<BufReader<ChildStdout>>,
) -> Result<()> {
    for (winner, method) in [
        ("bridge", "item/commandExecution/requestApproval"),
        ("app", "item/commandExecution/requestApproval"),
        ("file", "item/fileChange/requestApproval"),
    ] {
        let request = timeout(Duration::from_secs(120), async {
            loop {
                let line = reader.next_line().await?.context("App stream ended")?;
                let value: Value = serde_json::from_str(&line)?;
                if value["method"] == method {
                    return Ok::<_, anyhow::Error>(value);
                }
            }
        })
        .await??;
        ensure!(request["params"]["threadId"] == thread);
        if winner == "file" {
            ensure!(request["params"].get("changes").is_none());
        }
        let id = &request["id"];
        ensure!(id.is_string() || id.is_i64());
        let marker = home.join(format!("{winner}-approval.json"));
        fs::write(marker.with_extension("tmp"), serde_json::to_vec(id)?)?;
        fs::rename(marker.with_extension("tmp"), marker)?;
        wait(&home.join(format!("{winner}-app-answer"))).await?;
        // This also exercises a late answer from the original App after
        // Bridge has already cancelled the first native request.
        write(writer, json!({"id":id,"result":{"decision":"cancel"}})).await?;
    }
    Ok(())
}

// This exact executable acts as an isolated original App utility process. It
// starts the production candidate binary using the same inherited stdio API.
#[test]
#[ignore = "subprocess helper for the native candidate test"]
fn app_process_helper() {
    let Some(home) = env::var_os("CMB_HOSTED_APP_FIXTURE").map(PathBuf::from) else {
        return;
    };
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        if env::var_os("CMB_HOSTED_CREATION_FIXTURE").is_some() {
            let (mut child, mut writer, mut reader) = initialize_app_writer(&home).await?;
            wait(&home.join("created-thread")).await?;
            let thread = fs::read_to_string(home.join("created-thread"))?;
            write(&mut writer, json!({"id":"app-loaded","method":"thread/loaded/list","params":{}})).await?;
            let loaded = response(&mut reader, json!("app-loaded")).await?;
            ensure!(loaded["data"] == json!([thread]), "App did not own the single new thread");
            writer.shutdown().await?;
            drop(writer);
            ensure!(timeout(Duration::from_secs(15), child.wait()).await??.success());
            return Ok(());
        }
        // Unsubscribe is not an unload guarantee in the current protocol. Save
        // a real thread in an earlier writer, then end that writer completely.
        let (mut previous, mut input, output, unloaded) = start_app_writer(&home).await?;
        input.shutdown().await?; drop(input);
        ensure!(timeout(Duration::from_secs(15), previous.wait()).await??.success());
        drop(output);
        let (mut child, mut writer, mut reader, thread) = start_app_writer(&home).await?;
        fs::write(home.join("app-thread.json"), serde_json::to_vec(&json!({"thread":thread,"unloadedThread":unloaded,"adapterPid":child.id()}))?)?;
        if env::var_os("CMB_HOSTED_APPROVAL_FIXTURE").is_some() {
            exercise_app_approvals(&home, &thread, &mut writer, &mut reader).await?;
        }
        wait(&home.join("bridge-disconnected")).await?;
        ensure!(child.try_wait()?.is_none(), "private disconnect ended App adapter");
        write(&mut writer, json!({"id":"app-read-after-disconnect","method":"thread/read","params":{"threadId":thread,"includeTurns":false}})).await?;
        let read = response(&mut reader, json!("app-read-after-disconnect")).await?;
        ensure!(read["thread"]["id"] == thread, "App writer changed after private close");
        fs::write(home.join("app-survived"), b"same-writer")?;
        wait(&home.join("stop-app")).await?;
        writer.shutdown().await?; drop(writer);
        ensure!(timeout(Duration::from_secs(15), child.wait()).await??.success(), "adapter EOF did not exit normally");
        fs::write(home.join("app-exited"), b"normal")?;
        Ok::<_, anyhow::Error>(())
    }).unwrap();
}

#[tokio::test]
#[ignore = "set CMB_TEST_CODEX to current native Codex; runs production Hosted EXE in isolated homes"]
async fn candidate_executable_authenticates_one_native_writer_and_reaps_only_its_child()
-> Result<()> {
    native_candidate(false).await
}

#[tokio::test]
#[ignore = "set CMB_TEST_CODEX; validates immutable ordinary candidate, default home and native passthrough"]
async fn ordinary_executable_uses_its_private_home_and_preserves_native_auxiliary_calls()
-> Result<()> {
    native_candidate(true).await
}

struct NativeHome {
    _root: tempfile::TempDir,
    path: PathBuf,
}
impl NativeHome {
    fn new(ordinary: bool) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let path = if ordinary {
            root.path().join(".codex")
        } else {
            root.path().to_owned()
        };
        fs::create_dir_all(&path)?;
        Ok(Self { _root: root, path })
    }
    fn path(&self) -> &Path {
        &self.path
    }
}

async fn native_candidate(ordinary: bool) -> Result<()> {
    let native = PathBuf::from(env::var_os("CMB_TEST_CODEX").context("set CMB_TEST_CODEX")?)
        .canonicalize()?;
    let home = NativeHome::new(ordinary)?;
    // Run a regular packaged copy, independently of Cargo's hardlinked output.
    let adapter = home.path().join("bridge-codex-hosted.exe");
    fs::copy(
        env::var_os("CMB_TEST_HOSTED_ADAPTER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_bridge-codex-hosted").into()),
        &adapter,
    )?;
    let adapter = adapter.canonicalize()?;
    let application = bridge_platform::current_hosted_process()?.image_path;
    fs::write(
        home.path().join("config.toml"),
        r#"cli_auth_credentials_store = "file"
model_provider = "bridge_api"
model = "fixture-model"
[model_providers.bridge_api]
name = "Isolated fixture"
base_url = "http://127.0.0.1:1/v1"
requires_openai_auth = true
wire_api = "responses"
"#,
    )?;
    fs::write(
        home.path().join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-hosted-key"}"#,
    )?;
    let adapter = if ordinary {
        let prepared = Command::new(&adapter)
            .arg("--bridge-hosted-prepare-ordinary")
            .arg("--home")
            .arg(home.path())
            .arg("--application")
            .arg(&application)
            .arg("--native")
            .arg(&native)
            .arg("--consumer")
            .arg(&application)
            .creation_flags(0x0800_0000)
            .output()
            .await?;
        ensure!(
            prepared.status.success(),
            "ordinary prepare failed: {}",
            String::from_utf8_lossy(&prepared.stderr)
        );
        let value: Value = serde_json::from_slice(&prepared.stdout)?;
        let installed = PathBuf::from(
            value["adapter"]
                .as_str()
                .context("private adapter missing")?,
        );
        let files = bridge_platform::HostedFiles::open(home.path(), false)?
            .context("private records missing")?;
        files.verify_adapter(&installed)?;
        let foreign = home._root.path().join("foreign-home");
        fs::create_dir(&foreign)?;
        let version = Command::new(&installed)
            .arg("--version")
            .env("CODEX_HOME", &foreign)
            .creation_flags(0x0800_0000)
            .output()
            .await?;
        ensure!(
            version.status.success()
                && String::from_utf8_lossy(&version.stdout).contains("0.180.0"),
            "native auxiliary call changed"
        );
        ensure!(
            HostedEndpoint::discover(home.path())?.is_none(),
            "auxiliary call published a control endpoint"
        );
        installed
    } else {
        prepare(home.path(), &application, &native, &adapter, &application)?;
        adapter
    };
    let mut command = Command::new(&application);
    command
        .args(["--exact", "app_process_helper", "--ignored", "--nocapture"])
        .env_clear()
        .current_dir(home.path())
        .env("CMB_HOSTED_APP_FIXTURE", home.path())
        .env("CMB_HOSTED_ADAPTER", &adapter)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(fs::File::create(
            home.path().join("app-helper-errors.log"),
        )?))
        .kill_on_drop(true);
    for name in ["PATH", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"] {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    for name in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        command.env(name, home.path());
    }
    if ordinary {
        command
            .env("CMB_HOSTED_DEFAULT_HOME", "1")
            .env("USERPROFILE", home._root.path())
            .env("HOME", home._root.path());
    }
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env(name, "http://127.0.0.1:1");
    }
    command
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost");
    let mut app = command.spawn()?;
    let wait_app = wait(&home.path().join("app-thread.json")).await;
    if wait_app.is_err() {
        let detail = fs::read_to_string(home.path().join("adapter-errors.log")).unwrap_or_default();
        let helper =
            fs::read_to_string(home.path().join("app-helper-errors.log")).unwrap_or_default();
        anyhow::bail!("isolated App failed to initialize: {detail}; {helper}");
    }
    let thread: Value = serde_json::from_slice(&fs::read(home.path().join("app-thread.json"))?)?;
    let endpoint = timeout(Duration::from_secs(15), async {
        loop {
            if let Some(endpoint) = HostedEndpoint::discover(home.path())? {
                return Ok::<_, anyhow::Error>(endpoint);
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .context("private endpoint was not published");
    let endpoint = match endpoint {
        Ok(endpoint) => endpoint?,
        Err(error) => {
            let detail =
                fs::read_to_string(home.path().join("adapter-errors.log")).unwrap_or_default();
            anyhow::bail!("{error}: {detail}");
        }
    };
    ensure!(
        endpoint.processes().adapter.process.pid as u64
            == thread["adapterPid"]
                .as_u64()
                .context("adapter PID missing")?,
        "wrong adapter generation"
    );
    ensure!(
        endpoint
            .processes()
            .native
            .process
            .image_path
            .canonicalize()?
            == native
            && endpoint.processes().native.parent_pid == endpoint.processes().adapter.process.pid,
        "native process ancestry changed"
    );
    let native_process = endpoint.processes().native.process.clone();
    let client = endpoint.connect(Duration::from_secs(10)).await?;
    let result = client
        .request(
            client.generation(),
            "thread/read",
            json!({"threadId":thread["thread"],"includeTurns":false}),
            Duration::from_secs(10),
            None,
        )
        .await?;
    ensure!(
        result["thread"]["id"] == thread["thread"]
            && result["thread"]["modelProvider"] == "bridge_api",
        "private control used another writer/provider"
    );
    ensure!(
        PathBuf::from(result["thread"]["cwd"].as_str().context("cwd missing")?).canonicalize()?
            == home.path().canonicalize()?,
        "cwd changed"
    );
    ensure!(
        matches!(
            client
                .request(
                    client.generation(),
                    "thread/resume",
                    json!({"threadId":thread["thread"]}),
                    Duration::from_secs(2),
                    None
                )
                .await,
            Err(bridge_codex::app_server::AppServerError::NotSent(_))
        ),
        "private reads must not resume App threads"
    );
    let id = uuid::Uuid::parse_str(thread["thread"].as_str().context("thread ID missing")?)?;
    let codex = Codex::new(home.path().to_owned());
    ensure!(
        codex.provenance(id).await?.source == Source::Desktop,
        "fixture must retain App provenance"
    );
    let observation = codex.observe(id).await?;
    ensure!(
        observation.loaded && observation.owner_verified == Some(true),
        "passive Hosted observation did not verify the same writer"
    );
    let runtime = LocalRuntime::discover_for_source(home.path(), Source::Desktop)?;
    let unloaded = uuid::Uuid::parse_str(
        thread["unloadedThread"]
            .as_str()
            .context("unloaded thread missing")?,
    )?;
    let unused = PendingCodexThread::prepare(
        runtime.clone(),
        &codex,
        unloaded,
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .await?;
    let listing = client
        .request(
            client.generation(),
            "thread/loaded/list",
            json!({"limit":100}),
            Duration::from_secs(5),
            None,
        )
        .await?;
    ensure!(
        !unused.was_loaded(),
        "unloaded fixture is still reported loaded; native list: {listing}"
    );
    ensure!(
        matches!(
            unused.resume(Duration::from_secs(5)).await,
            Err(bridge_codex::ResumeFailure::NotSent(_))
        ),
        "Hosted attachment must not load a saved thread"
    );
    let pending = PendingCodexThread::prepare(
        runtime.clone(),
        &codex,
        id,
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .await?;
    ensure!(pending.was_loaded(), "App thread must already be loaded");
    // The Hosted router rejects thread/resume. This public entry must adopt the
    // loaded App thread without sending that native operation.
    let live = pending.resume(Duration::from_secs(5)).await?;
    let owner = live.owner().await?;
    ensure!(
        owner.runtime.socket.hosted().is_some() && owner.runtime.daemon.pid == native_process.pid,
        "live session changed Hosted owner"
    );
    live.close().await;
    client.close().await;
    fs::write(home.path().join("bridge-disconnected"), b"closed")?;
    wait(&home.path().join("app-survived")).await?;
    endpoint.verify()?;
    // A second admitted connection retains the same writer and generation.
    let second = endpoint.connect(Duration::from_secs(10)).await?;
    ensure!(
        second.hosted_identity() == client.hosted_identity(),
        "reconnect changed writer"
    );
    second.close().await;
    fs::write(home.path().join("stop-app"), b"eof")?;
    ensure!(
        timeout(Duration::from_secs(20), app.wait())
            .await??
            .success(),
        "App helper failed"
    );
    ensure!(
        home.path().join("app-exited").is_file() && !endpoint.record_path().exists(),
        "active record survived normal EOF"
    );
    ensure!(
        !bridge_platform::process_generation_matches(
            native_process.pid,
            &native_process.creation_time_100ns.to_string(),
            None
        )?,
        "owned native child survived App EOF"
    );
    ensure!(
        endpoint.verify().is_err(),
        "closed generation retained control"
    );
    println!(
        "production Rust EXE, kernel peer admission, same PID/home/thread/provider/cwd, source-selected passive observation and live attachment without resume, private reconnect, independent disconnect, normal App EOF and exact child reaping verified"
    );
    if ordinary {
        println!(
            "immutable private ordinary component, no explicit CODEX_HOME, foreign-home native auxiliary passthrough and no user environment registration verified"
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "set CMB_TEST_HOSTED_LAUNCH_APP to the native-fixtures hosted-app-native example"]
async fn native_eof_exits_the_candidate_while_app_stdin_remains_open() -> Result<()> {
    for protocol_error in [false, true] {
        native_exit_case(protocol_error).await?;
    }
    Ok(())
}

async fn native_exit_case(protocol_error: bool) -> Result<()> {
    let home = tempfile::tempdir()?;
    let application = bridge_platform::current_hosted_process()?.image_path;
    let native = PathBuf::from(
        env::var_os("CMB_TEST_HOSTED_LAUNCH_APP").context("native exit fixture missing")?,
    )
    .canonicalize()?;
    let adapter = home.path().join("bridge-codex-hosted.exe");
    fs::copy(env!("CARGO_BIN_EXE_bridge-codex-hosted"), &adapter)?;
    fs::write(
        home.path().join("native-exit-before-ready"),
        b"isolated native EOF",
    )?;
    if protocol_error {
        fs::write(home.path().join("native-protocol-error"), b"invalid frame")?;
    }
    prepare(home.path(), &application, &native, &adapter, &application)?;
    let mut child = Command::new(&adapter)
        .args(["app-server", "--listen", "stdio://"])
        .env("CODEX_HOME", home.path())
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut app_input = child.stdin.take().context("App stdin missing")?;
    // No newline and no EOF: the pending App frame cannot complete on its own.
    app_input.write_all(b"{").await?;
    app_input.flush().await?;
    let status = timeout(Duration::from_secs(10), child.wait())
        .await
        .context("candidate waited for App stdin after native EOF")??;
    ensure!(
        status.success() != protocol_error,
        "candidate did not preserve the native forwarding result"
    );
    ensure!(
        home.path().join("native-fixture-exited").is_file(),
        "candidate returned before settling its native child"
    );
    ensure!(
        HostedEndpoint::discover(home.path())?.is_none(),
        "uninitialized native published control"
    );
    drop(app_input);
    Ok(())
}

#[tokio::test]
async fn unselected_app_parent_is_rejected_before_a_native_writer_is_started() -> Result<()> {
    let home = tempfile::tempdir()?;
    let current = bridge_platform::current_hosted_process()?.image_path;
    let other_app = home.path().join("Selected App.exe");
    let adapter = home.path().join("bridge-codex-hosted.exe");
    fs::copy(&current, &other_app)?;
    fs::copy(env!("CARGO_BIN_EXE_bridge-codex-hosted"), &adapter)?;
    prepare(home.path(), &other_app, &current, &adapter, &current)?;
    let result = timeout(
        Duration::from_secs(10),
        Command::new(&adapter)
            .arg("app-server")
            .env("CODEX_HOME", home.path())
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    let stderr = String::from_utf8(result.stderr)?;
    ensure!(
        !result.status.success() && stderr.contains("父进程不是已选原 App"),
        "unselected parent rejection was not proven: {stderr}"
    );
    ensure!(
        HostedEndpoint::discover(home.path())?.is_none(),
        "unselected parent published control"
    );
    Ok(())
}
