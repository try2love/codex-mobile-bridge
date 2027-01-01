//! Isolated App fixture for production ordinary-launch validation.
//! All configuration and native state belong to the explicitly selected test home.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod fixture {
    use anyhow::{Context, Result, ensure};
    use serde_json::{Value, json};
    use std::{env, fs, path::Path, process::Stdio, time::Duration};
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
        process::{ChildStdin, ChildStdout, Command},
        time::{sleep, timeout},
    };

    async fn wait(home: &Path, name: &str) -> Result<()> {
        timeout(Duration::from_secs(120), async {
            while !home.join(name).try_exists()? {
                sleep(Duration::from_millis(25)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("native fixture waiting for {name} timed out"))?
    }

    async fn call(
        writer: &mut ChildStdin,
        reader: &mut Lines<BufReader<ChildStdout>>,
        id: u32,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        writer
            .write_all(&serde_json::to_vec(
                &json!({"id":id,"method":method,"params":params}),
            )?)
            .await?;
        writer.write_all(b"\n").await?;
        writer.flush().await?;
        timeout(Duration::from_secs(15), async {
            loop {
                let line = reader.next_line().await?.context("native EOF")?;
                let response: Value = serde_json::from_str(&line)?;
                if response.get("method").is_none() && response["id"] == id {
                    ensure!(
                        response["error"].is_null(),
                        "native fixture request rejected"
                    );
                    return Ok(response["result"].clone());
                }
            }
        })
        .await
        .with_context(|| format!("native fixture {method} request {id} timed out"))?
    }

    pub async fn run(home: &Path) -> Result<()> {
        ensure!(
            env::var_os("CMB_CODEX_DESKTOP_CONFIGURATION").is_none()
                && env::var_os("ELECTRON_RUN_AS_NODE").is_none()
                && env::var_os("NODE_OPTIONS").is_none(),
            "foreign launch injection survived"
        );
        ensure!(
            env::var_os("CODEX_SQLITE_HOME").is_some_and(|path| Path::new(&path) == home),
            "SQLite home changed"
        );
        if home.join("simulate-unready").exists() {
            fs::write(home.join("fixture-started"), b"without-writer")?;
            return wait(home, "stop-app").await;
        }
        let adapter = env::var_os("CODEX_CLI_PATH").context("ordinary adapter missing")?;
        let mut command = Command::new(adapter);
        command.env_clear();
        for name in ["PATH", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        let temp = home.join("temp");
        fs::create_dir_all(&temp)?;
        // Keep native plugin sync and telemetry off the network during the
        // production launch deadline, and helper binaries outside TEMP.
        let mut child = command
            .env("CODEX_HOME", home)
            .env("CODEX_SQLITE_HOME", home)
            .env("USERPROFILE", home)
            .env("HOME", home)
            .env("APPDATA", home)
            .env("LOCALAPPDATA", home)
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("ALL_PROXY", "http://127.0.0.1:1")
            .env("NO_PROXY", "127.0.0.1,localhost")
            .args(["app-server", "--listen", "stdio://"])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(fs::File::create(
                home.join("fixture-native-errors.log"),
            )?))
            .kill_on_drop(true)
            .spawn()?;
        let mut writer = child.stdin.take().context("stdin missing")?;
        let mut reader = BufReader::new(child.stdout.take().context("stdout missing")?).lines();
        let initialized = call(&mut writer, &mut reader, 1, "initialize",
            json!({"clientInfo":{"name":"cmb_native_fixture","version":"1"},"capabilities":{"experimentalApi":true}})).await?;
        ensure!(
            Path::new(initialized["codexHome"].as_str().context("home missing")?).canonicalize()?
                == home.canonicalize()?,
            "home mismatch"
        );
        writer.write_all(b"{\"method\":\"initialized\"}\n").await?;
        writer.flush().await?;
        let thread = call(&mut writer, &mut reader, 2, "thread/start",
            json!({"cwd":home,"model":"fixture-model","modelProvider":"bridge_api","approvalPolicy":"on-request","sandbox":"read-only"})).await?;
        let thread = thread["thread"]["id"]
            .as_str()
            .context("thread missing")?
            .to_owned();
        fs::write(home.join("fixture-thread"), &thread)?;
        wait(home, "bridge-disconnected").await?;
        let read = call(
            &mut writer,
            &mut reader,
            3,
            "thread/read",
            json!({"threadId":thread,"includeTurns":false}),
        )
        .await?;
        ensure!(
            read["thread"]["id"] == thread,
            "App writer changed after release"
        );
        fs::write(home.join("app-survived"), b"same-writer")?;
        wait(home, "stop-app").await?;
        writer.shutdown().await?;
        drop(writer);
        // The real App keeps draining notifications during shutdown. Leaving
        // a Windows anonymous stdout pipe unread can prevent the adapter from
        // completing its final writes and exiting after stdin EOF.
        let status = timeout(Duration::from_secs(15), async {
            loop {
                tokio::select! {
                    status = child.wait() => return status,
                    line = reader.next_line() => {
                        if line?.is_none() { return child.wait().await; }
                    }
                }
            }
        })
        .await
        .context("native fixture adapter did not exit after drained EOF")??;
        ensure!(status.success(), "adapter EOF failed");
        fs::write(home.join("app-exited"), b"normal")?;
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    let Some(home) = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from) else {
        std::process::exit(2)
    };
    if home.join("native-exit-before-ready").is_file() {
        // Native-process fixture: let the adapter start its stdin read, then
        // close stdout before initialization while the App keeps stdin open.
        std::thread::sleep(std::time::Duration::from_millis(500));
        if home.join("native-protocol-error").is_file() {
            use std::io::Write;
            println!("invalid native frame");
            let _ = std::io::stdout().flush();
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let _ = std::fs::write(home.join("native-fixture-exited"), b"normal native exit");
        return;
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let result = runtime.block_on(fixture::run(&home));
    runtime.shutdown_background();
    if let Err(error) = result {
        let _ = std::fs::write(home.join("fixture-app-error"), format!("{error:#}"));
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {}
