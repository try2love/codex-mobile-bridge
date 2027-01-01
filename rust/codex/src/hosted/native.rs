use super::*;
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{env, fs, process::Stdio};
use tokio::{
    io::{duplex, split},
    process::Command,
    time::timeout,
};

#[tokio::test]
#[ignore = "set CMB_TEST_CODEX to the current absolute native Codex executable"]
async fn original_stdio_and_bridge_share_one_current_native_process() -> Result<()> {
    let executable = PathBuf::from(env::var_os("CMB_TEST_CODEX").context("set CMB_TEST_CODEX")?);
    ensure!(
        executable.is_absolute() && executable.is_file(),
        "native executable required"
    );
    let home = tempfile::tempdir()?;
    let cwd = tempfile::tempdir()?;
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
    let mut command = Command::new(&executable);
    command
        .env_clear()
        .current_dir(cwd.path())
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
        .env("CODEX_HOME", home.path())
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost");
    command
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(fs::File::create(
            home.path().join("native-stderr.log"),
        )?));
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn()?;
    let pid = child.id().context("native PID missing")?;
    let native_input = child.stdout.take().context("native stdout missing")?;
    let native_output = child.stdin.take().context("native stdin missing")?;
    let (host, control) = StdioHost::new(home.path().to_owned(), pid, true);
    let (app, native_app) = duplex(256 * 1024);
    let (reader, mut writer) = split(app);
    let (host_app_read, host_app_write) = split(native_app);
    let task =
        tokio::spawn(host.forward(host_app_read, host_app_write, native_input, native_output));
    let mut frames = Frames::new(reader);
    write_frame(
        &mut writer,
        &json!({"id":"app-init","method":"initialize","params":{
            "clientInfo":{"name":"codex_mobile_bridge_host_fixture","version":"0.1.1"},
            "capabilities":{"experimentalApi":true}
        }}),
    )
    .await?;
    let initialized = timeout(Duration::from_secs(15), frames.next())
        .await??
        .context("initialize response missing")?;
    ensure!(
        initialized["id"] == "app-init" && initialized["error"].is_null(),
        "App initialization rejected"
    );
    write_frame(&mut writer, &json!({"method":"initialized"})).await?;
    let mut state = control.state.clone();
    let identity = timeout(
        Duration::from_secs(10),
        state.wait_for(|value| value.is_some()),
    )
    .await??
    .clone()
    .context("native proof missing")?;
    ensure!(identity.native_pid == pid, "wrong native writer");
    write_frame(
        &mut writer,
        &json!({"id":7,"method":"thread/start","params":{
            "cwd":cwd.path(),"model":"fixture-model","modelProvider":"bridge_api",
            "approvalPolicy":"on-request","sandbox":"read-only"
        }}),
    )
    .await?;
    let thread = timeout(Duration::from_secs(15), async {
        loop {
            let value = frames.next().await?.context("App stream ended")?;
            if value["id"] == 7 && value.get("method").is_none() {
                ensure!(value["error"].is_null(), "thread/start rejected");
                return Ok::<_, anyhow::Error>(
                    value["result"]["thread"]["id"]
                        .as_str()
                        .context("thread ID missing")?
                        .to_owned(),
                );
            }
        }
    })
    .await??;
    let result = control
        .request(
            identity.generation,
            "thread/read",
            json!({"threadId":thread,"includeTurns":false}),
            false,
            Duration::from_secs(10),
        )
        .await?;
    ensure!(
        result["error"].is_null() && result["result"]["thread"]["id"] == thread,
        "Bridge read used another writer"
    );
    ensure!(
        result["result"]["thread"]["modelProvider"] == "bridge_api",
        "provider changed"
    );
    let actual = result["result"]["thread"]["cwd"]
        .as_str()
        .context("cwd missing")?;
    ensure!(
        PathBuf::from(actual).canonicalize()? == cwd.path().canonicalize()?,
        "cwd changed"
    );
    drop(control);
    write_frame(&mut writer, &json!({"id":"app-still-live","method":"thread/read","params":{"threadId":thread,"includeTurns":false}})).await?;
    timeout(Duration::from_secs(10), async {
        loop {
            let value = frames
                .next()
                .await?
                .context("App stream ended after Bridge disconnect")?;
            if value["id"] == "app-still-live" {
                ensure!(
                    value["result"]["thread"]["id"] == thread,
                    "App thread changed"
                );
                break Ok::<_, anyhow::Error>(());
            }
        }
    })
    .await??;
    ensure!(
        child.try_wait()?.is_none(),
        "Bridge disconnect ended native writer"
    );
    writer.shutdown().await?;
    timeout(Duration::from_secs(10), task).await???;
    ensure!(
        timeout(Duration::from_secs(10), child.wait())
            .await??
            .success(),
        "native writer did not stop normally"
    );
    println!(
        "current stdio protocol, original App IDs, same PID/home/thread/provider/cwd, private reads, independent Bridge disconnect and normal EOF verified"
    );
    Ok(())
}
