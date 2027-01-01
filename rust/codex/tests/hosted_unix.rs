#![cfg(any(target_os = "linux", target_os = "macos"))]
//! Isolated original-App stand-in using the installed current native writer.
//! No real account, profile, application launch registration or model is used.
use anyhow::{Context, Result, ensure};
use bridge_codex::{
    LocalRuntime,
    hosted::unix::{self, HostedEndpoint},
};
use bridge_domain::Source;
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    time::timeout,
};

async fn app_request(
    writer: &mut ChildStdin,
    reader: &mut BufReader<ChildStdout>,
    id: &str,
    method: &str,
    params: Value,
) -> Result<Value> {
    writer
        .write_all(
            (serde_json::to_string(&json!({"id":id,"method":method,"params":params}))? + "\n")
                .as_bytes(),
        )
        .await?;
    writer.flush().await?;
    timeout(Duration::from_secs(15), async {
        loop {
            let mut line = String::new();
            ensure!(
                reader.read_line(&mut line).await? > 0,
                "original App stream ended"
            );
            let value: Value = serde_json::from_str(&line)?;
            if value["id"] == id && value.get("method").is_none() {
                ensure!(value.get("error").is_none(), "{method}: {}", value["error"]);
                return Ok(value["result"].clone());
            }
        }
    })
    .await?
}

#[tokio::test]
#[ignore = "set CMB_TEST_CODEX and CMB_TEST_HOSTED_ADAPTER to current absolute native executables; run alone"]
async fn original_unix_stdio_shares_one_writer_and_revocation_preserves_app() -> Result<()> {
    exercise_original_stdio(false).await
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "set CMB_TEST_CODEX and CMB_TEST_HOSTED_ADAPTER; runs an isolated App and utility process chain"]
async fn original_unix_utility_keeps_the_root_app_and_native_writer() -> Result<()> {
    exercise_original_stdio(true).await
}

async fn exercise_original_stdio(utility: bool) -> Result<()> {
    let native = PathBuf::from(env::var_os("CMB_TEST_CODEX").context("set CMB_TEST_CODEX")?)
        .canonicalize()?;
    let source = PathBuf::from(
        env::var_os("CMB_TEST_HOSTED_ADAPTER").context("set CMB_TEST_HOSTED_ADAPTER")?,
    )
    .canonicalize()?;
    let executable = env::current_exe()?.canonicalize()?;
    let temp = tempfile::Builder::new()
        .prefix("c-")
        .tempdir_in(fs::canonicalize("/tmp")?)?;
    let root = temp.path().canonicalize()?;
    let home = root.join("home");
    let cwd = root.join("work");
    fs::create_dir(&home)?;
    fs::create_dir(&cwd)?;
    let model = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = model.local_addr()?.port();
    let (requested, request) = tokio::sync::oneshot::channel();
    let model_task = tokio::spawn(async move {
        let (mut socket, _) = model.accept().await?;
        let mut bytes = [0; 8192];
        ensure!(socket.read(&mut bytes).await? > 0, "model request missing");
        let _ = requested.send(());
        std::future::pending::<()>().await;
        Ok::<_, anyhow::Error>(())
    });
    fs::write(
        home.join("config.toml"),
        format!(
            r#"cli_auth_credentials_store = "file"
model_provider = "bridge_api"
model = "fixture-model"
[model_providers.bridge_api]
name = "Isolated native fixture"
base_url = "http://127.0.0.1:{port}/v1"
requires_openai_auth = true
wire_api = "responses"
"#
        ),
    )?;
    fs::write(
        home.join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-unix-hosted-key"}"#,
    )?;
    let before_config = fs::read(home.join("config.toml"))?;
    let before_auth = fs::read(home.join("auth.json"))?;
    let application = if utility {
        fs::canonicalize("/bin/sh")?
    } else {
        executable.clone()
    };
    let adapter = unix::prepare(&home, &application, &native, &source, &executable)?;
    let mut command = if utility {
        let mut command = Command::new(&application);
        command
            .args(["-c", "\"$1\" -c '\"$1\" app-server --listen stdio://; result=$?; exit \"$result\"' utility \"$2\"; result=$?; exit \"$result\"", "app"])
            .arg(&application)
            .arg(&adapter);
        command
    } else {
        let mut command = Command::new(&adapter);
        command.args(["app-server", "--listen", "stdio://"]);
        command
    };
    command
        .env_clear()
        .current_dir(&cwd)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &root)
        .env("CODEX_HOME", &home)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(fs::File::create(
            root.join("adapter-stderr.log"),
        )?))
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let launched_pid = child.id().context("launched PID missing")?;
    let mut writer = child.stdin.take().context("stdin missing")?;
    let mut reader = BufReader::new(child.stdout.take().context("stdout missing")?);
    app_request(&mut writer, &mut reader, "app-init", "initialize", json!({"clientInfo":{"name":"codex_mobile_bridge_host_fixture","version":"0.1.1"},"capabilities":{"experimentalApi":true}})).await.with_context(|| {
        format!(
            "adapter initialization failed: {}",
            fs::read_to_string(root.join("adapter-stderr.log")).unwrap_or_default()
        )
    })?;
    writer.write_all(b"{\"method\":\"initialized\"}\n").await?;
    writer.flush().await?;
    let endpoint = timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(Some(endpoint)) = HostedEndpoint::discover(&home) {
                return Ok::<_, anyhow::Error>(endpoint);
            }
            ensure!(
                child.try_wait()?.is_none(),
                "adapter exited before publication"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await??;
    if utility {
        assert_eq!(endpoint.processes().app.pid, launched_pid);
        assert!(endpoint.processes().host.is_some());
    } else {
        assert_eq!(endpoint.processes().adapter.pid, launched_pid);
        assert_eq!(endpoint.processes().app.pid, std::process::id());
        assert!(endpoint.processes().host.is_none());
    }
    let native_pid = endpoint.identity().native_pid;
    let thread = app_request(&mut writer, &mut reader, "app-thread", "thread/start", json!({"cwd":cwd,"model":"fixture-model","modelProvider":"bridge_api","approvalPolicy":"on-request","sandbox":"read-only"})).await?["thread"]["id"].as_str().context("thread ID missing")?.to_owned();
    let runtime = LocalRuntime::discover_for_source(&home, Source::Desktop)?;
    assert!(runtime.is_hosted());
    let connected = runtime.connect_existing(Duration::from_secs(10)).await?;
    let owner = connected.owner.as_ref().context("Hosted owner missing")?;
    assert_eq!(owner.daemon.pid, native_pid);
    runtime.verify_owner(&connected.client, owner).await?;
    assert!(runtime.connect_cli_creator().await.is_err());
    let creator = runtime.connect_app_creator().await?;
    assert_eq!(
        creator
            .owner
            .as_ref()
            .context("creator owner missing")?
            .daemon
            .pid,
        native_pid
    );
    let created = creator.client.request(creator.client.generation(), "thread/start", json!({"cwd":cwd,"model":"fixture-model","modelProvider":"bridge_api","approvalPolicy":"on-request","sandbox":"read-only"}), Duration::from_secs(10), None).await?;
    let created_id = created["thread"]["id"]
        .as_str()
        .context("created thread missing")?;
    let visible = app_request(
        &mut writer,
        &mut reader,
        "app-created-by-bridge",
        "thread/read",
        json!({"threadId":created_id,"includeTurns":false}),
    )
    .await?;
    assert_eq!(visible["thread"]["id"], created_id);
    creator.client.close().await;
    let read = connected
        .client
        .request(
            connected.client.generation(),
            "thread/read",
            json!({"threadId":thread,"includeTurns":false}),
            Duration::from_secs(10),
            None,
        )
        .await?;
    assert_eq!(read["thread"]["id"], thread);
    assert_eq!(read["thread"]["modelProvider"], "bridge_api");
    let started = connected.client.request(connected.client.generation(), "turn/start", json!({"threadId":thread,"input":[{"type":"text","text":"isolated native transport fixture","text_elements":[]}]}), Duration::from_secs(10), None).await?;
    let turn = started["turn"]["id"].as_str().context("turn ID missing")?;
    if !matches!(timeout(Duration::from_secs(5), request).await, Ok(Ok(()))) {
        let state = connected
            .client
            .request(
                connected.client.generation(),
                "thread/read",
                json!({"threadId":thread,"includeTurns":true}),
                Duration::from_secs(10),
                None,
            )
            .await?;
        let last = state["thread"]["turns"]
            .as_array()
            .and_then(|turns| turns.last());
        anyhow::bail!(
            "fixture turn did not reach the isolated provider: {}",
            last.map(|t| json!({"status":t["status"],"error":t["error"]}))
                .unwrap_or(Value::Null)
        );
    }
    connected
        .client
        .request(
            connected.client.generation(),
            "turn/interrupt",
            json!({"threadId":thread,"turnId":turn}),
            Duration::from_secs(10),
            None,
        )
        .await?;
    let still = app_request(
        &mut writer,
        &mut reader,
        "app-shared",
        "thread/read",
        json!({"threadId":thread,"includeTurns":false}),
    )
    .await?;
    assert_eq!(still["thread"]["id"], thread);
    unix::set_enabled(&home, false)?;
    timeout(Duration::from_secs(5), async {
        while connected.client.is_connected() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert!(HostedEndpoint::discover(&home)?.is_none());
    assert!(child.try_wait()?.is_none());
    let after = app_request(
        &mut writer,
        &mut reader,
        "app-after-release",
        "thread/read",
        json!({"threadId":thread,"includeTurns":false}),
    )
    .await?;
    assert_eq!(after["thread"]["id"], thread);
    assert_eq!(fs::read(home.join("config.toml"))?, before_config);
    assert_eq!(fs::read(home.join("auth.json"))?, before_auth);
    drop(writer);
    assert!(
        timeout(Duration::from_secs(10), child.wait())
            .await??
            .success()
    );
    // A later original-App launch still works with its saved adapter after revocation.
    let mut released = command.spawn()?;
    let mut output = BufReader::new(released.stdout.take().context("released stdout missing")?);
    let mut input = released.stdin.take().context("released stdin missing")?;
    app_request(&mut input, &mut output, "released-init", "initialize", json!({"clientInfo":{"name":"codex_mobile_bridge_host_fixture","version":"0.1.1"},"capabilities":{"experimentalApi":true}})).await?;
    input.write_all(b"{\"method\":\"initialized\"}\n").await?;
    input.flush().await?;
    let diagnostics = app_request(
        &mut input,
        &mut output,
        "released-diagnostics",
        "server/diagnostics",
        json!({}),
    )
    .await?;
    assert!(diagnostics.is_object());
    assert!(unix::ordinary_status(&home)?.disabled);
    assert!(HostedEndpoint::discover(&home)?.is_none());
    drop(input);
    assert!(
        timeout(Duration::from_secs(10), released.wait())
            .await??
            .success()
    );
    model_task.abort();
    let _ = model_task.await;
    Ok(())
}
