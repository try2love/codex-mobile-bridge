use super::*;
use crate::hosted::windows::HostedEndpoint;
use std::{env, process::Stdio, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

async fn wait(path: &Path) -> Result<()> {
    timeout(Duration::from_secs(30), async {
        while !path.try_exists()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "set CMB_TEST_CODEX, CMB_TEST_HOSTED_APP and CMB_TEST_HOSTED_ADAPTER; uses a fake environment and real writer"]
async fn release_closes_bridge_and_preserves_the_app_writer() -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path();
    let application =
        PathBuf::from(env::var_os("CMB_TEST_HOSTED_APP").context("App fixture missing")?)
            .canonicalize()?;
    let native = PathBuf::from(env::var_os("CMB_TEST_CODEX").context("native CLI missing")?)
        .canonicalize()?;
    let source = PathBuf::from(
        env::var_os("CMB_TEST_HOSTED_ADAPTER").context("production adapter missing")?,
    )
    .canonicalize()?;
    let consumer = bridge_platform::current_hosted_process()?.image_path;
    fs::write(
        home.join("config.toml"),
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
        home.join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-hosted-key"}"#,
    )?;
    let adapter = prepare_ordinary(home, &application, &native, &source, &consumer)?;
    let files = HostedFiles::open(home, false)?.context(INVALID)?;
    let environment = TestEnvironment::default();
    enable(&files, &environment, None)?;
    let mut command = Command::new(&application);
    command
        .args(["--exact", "app_process_helper", "--ignored", "--nocapture"])
        .env_clear()
        .current_dir(home)
        .env("CMB_HOSTED_APP_FIXTURE", home)
        .env("CMB_HOSTED_ADAPTER", &adapter)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(fs::File::create(home.join("app-errors.log"))?))
        .kill_on_drop(true);
    for key in ["PATH", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        command.env(key, home);
    }
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        command.env(key, "http://127.0.0.1:1");
    }
    command
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost");
    let mut app = command.spawn()?;
    wait(&home.join("app-thread.json")).await?;
    let endpoint = HostedEndpoint::discover(home)?.context("Hosted endpoint missing")?;
    let native = endpoint.processes().native.process.clone();
    let client = endpoint.connect(Duration::from_secs(10)).await?;
    disable(&files, &environment)?;
    assert_eq!(environment.capture()?, None);
    ensure!(
        endpoint.verify().is_err(),
        "release retained owner authority"
    );
    timeout(Duration::from_secs(5), async {
        while client.is_connected() || endpoint.record_path().try_exists()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("private connections were not revoked")??;
    ensure!(app.try_wait()?.is_none(), "release ended the original App");
    fs::write(home.join("bridge-disconnected"), b"released")?;
    wait(&home.join("app-survived")).await?;
    ensure!(
        bridge_platform::process_generation_matches(
            native.pid,
            &native.creation_time_100ns.to_string(),
            None
        )?,
        "release ended the native writer"
    );
    fs::write(home.join("stop-app"), b"eof")?;
    ensure!(
        timeout(Duration::from_secs(20), app.wait())
            .await??
            .success(),
        "App EOF failed"
    );
    ensure!(
        !bridge_platform::process_generation_matches(
            native.pid,
            &native.creation_time_100ns.to_string(),
            None
        )?,
        "native writer survived App EOF"
    );
    println!(
        "real ordinary adapter release verified: durable disable, Bridge connections closed, original App still reads the same writer, normal EOF reaps its child; no user environment writes"
    );
    Ok(())
}
