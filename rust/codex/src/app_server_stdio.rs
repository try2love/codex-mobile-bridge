use serde_json::{Value, json};
use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    time::timeout,
};

const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
pub(crate) const APP_SERVER_CLIENT_NAME: &str = "codex_mobile_bridge";

#[derive(Debug, Eq, PartialEq)]
pub enum StdioRequestError {
    NotSent(String),
    Unknown(String),
}

pub struct StdioAppServer {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    next_id: u64,
    unusable: bool,
    request_timeout: Duration,
    exit_timeout: Duration,
    server_info: Value,
}

impl StdioAppServer {
    pub async fn launch(
        executable: impl AsRef<OsStr>,
        home: &Path,
        cwd: &Path,
        request_timeout: Duration,
    ) -> std::result::Result<Self, StdioRequestError> {
        let arguments = [
            OsStr::new("app-server"),
            OsStr::new("--listen"),
            OsStr::new("stdio://"),
        ];
        Self::launch_command(
            executable.as_ref(),
            &arguments,
            home,
            cwd,
            request_timeout,
            false,
        )
        .await
    }

    async fn launch_command(
        executable: &OsStr,
        arguments: &[&OsStr],
        home: &Path,
        cwd: &Path,
        request_timeout: Duration,
        protocol_on_stderr: bool,
    ) -> std::result::Result<Self, StdioRequestError> {
        let home = canonical_directory(home).map_err(StdioRequestError::NotSent)?;
        let cwd = canonical_directory(cwd).map_err(StdioRequestError::NotSent)?;
        let executable = Path::new(executable)
            .canonicalize()
            .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
        if !executable.is_file() {
            return Err(StdioRequestError::NotSent(
                "Codex runtime is not a regular file".into(),
            ));
        }
        let mut server = Self::spawn_command(
            executable.as_os_str(),
            arguments,
            &home,
            &cwd,
            request_timeout,
            protocol_on_stderr,
        )
        .await?;
        let info = server
            .request(
                "initialize",
                json!({
                    "clientInfo":{"name":APP_SERVER_CLIENT_NAME,"version":"1"},
                    "capabilities":{"experimentalApi":true}
                }),
            )
            .await?;
        let actual_home = info
            .get("codexHome")
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| {
                StdioRequestError::NotSent("Codex runtime returned no data directory".into())
            })?;
        let actual_home = Path::new(actual_home)
            .canonicalize()
            .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
        if actual_home != home {
            return Err(StdioRequestError::NotSent(
                "Codex runtime belongs to a different data directory".into(),
            ));
        }
        if crate::app_server::current_server_version(&info).is_none() {
            return Err(StdioRequestError::NotSent(
                "Codex app-server 握手缺少有效的服务标识".into(),
            ));
        }
        server
            .notify("initialized", json!({}))
            .await
            .map_err(|error| match error {
                StdioRequestError::Unknown(message) => StdioRequestError::NotSent(message),
                other => other,
            })?;
        let diagnostics = server.request("server/diagnostics", json!({})).await;
        let verified = server.child.id().is_some_and(|pid| {
            diagnostics
                .as_ref()
                .is_ok_and(|reply| crate::app_server::matches_server_process(reply, pid))
        });
        if !verified {
            let _ = server.close().await;
            return Err(StdioRequestError::NotSent(
                "无法确认 Codex 原生连接属于当前 stdio 子进程".into(),
            ));
        }
        server.server_info = info;
        Ok(server)
    }

    async fn spawn_command(
        executable: &OsStr,
        arguments: &[&OsStr],
        home: &Path,
        cwd: &Path,
        request_timeout: Duration,
        protocol_on_stderr: bool,
    ) -> std::result::Result<Self, StdioRequestError> {
        let mut command = Command::new(executable);
        command
            .args(arguments)
            .current_dir(cwd)
            .env("CODEX_HOME", home)
            .stdin(Stdio::piped())
            .stdout(if protocol_on_stderr {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(if protocol_on_stderr {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            command.creation_flags(0x0800_0000);
        }
        let mut child = command
            .spawn()
            .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
        let input = child.stdin.take().ok_or_else(|| {
            StdioRequestError::NotSent("Codex app-server stdin is unavailable".into())
        })?;
        let output: Box<dyn AsyncRead + Send + Unpin> = if protocol_on_stderr {
            Box::new(child.stderr.take().ok_or_else(|| {
                StdioRequestError::NotSent("Codex app-server stderr is unavailable".into())
            })?)
        } else {
            Box::new(child.stdout.take().ok_or_else(|| {
                StdioRequestError::NotSent("Codex app-server stdout is unavailable".into())
            })?)
        };
        Ok(Self {
            child,
            input: Some(input),
            output: BufReader::new(output),
            next_id: 1,
            unusable: false,
            request_timeout,
            exit_timeout: Duration::from_secs(10),
            server_info: Value::Null,
        })
    }

    pub fn server_info(&self) -> &Value {
        &self.server_info
    }

    pub async fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> std::result::Result<Value, StdioRequestError> {
        if self.unusable {
            return Err(StdioRequestError::Unknown(
                "Codex app-server stream is no longer synchronized".into(),
            ));
        }
        if method.trim().is_empty() || method.len() > 200 || method.chars().any(char::is_control) {
            return Err(StdioRequestError::NotSent(
                "Invalid app-server method".into(),
            ));
        }
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| StdioRequestError::NotSent("app-server request ID exhausted".into()))?;
        let mut bytes = serde_json::to_vec(&json!({"id":id,"method":method,"params":params}))
            .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(StdioRequestError::NotSent(
                "app-server request exceeds the message limit".into(),
            ));
        }
        bytes.push(b'\n');
        let operation = async {
            let input = self.input.as_mut().ok_or_else(|| {
                StdioRequestError::NotSent("Codex app-server input is closed".into())
            })?;
            input
                .write_all(&bytes)
                .await
                .map_err(|error| StdioRequestError::Unknown(error.to_string()))?;
            input
                .flush()
                .await
                .map_err(|error| StdioRequestError::Unknown(error.to_string()))?;
            loop {
                let response = read_message(&mut self.output)
                    .await
                    .map_err(StdioRequestError::Unknown)?
                    .ok_or_else(|| {
                        StdioRequestError::Unknown("Codex app-server closed before replying".into())
                    })?;
                if response.get("id").is_none() {
                    continue;
                }
                if response.get("id") != Some(&json!(id)) {
                    return Err(StdioRequestError::Unknown(
                        "Codex app-server returned an unexpected response ID".into(),
                    ));
                }
                if let Some(error) = response.get("error") {
                    return Err(StdioRequestError::Unknown(format!(
                        "Codex app-server returned an error for {method}: {error}"
                    )));
                }
                return response.get("result").cloned().ok_or_else(|| {
                    StdioRequestError::Unknown(
                        "Codex app-server response contains no result".into(),
                    )
                });
            }
        };
        let result = match timeout(self.request_timeout, operation).await {
            Ok(result) => result,
            Err(_) => Err(StdioRequestError::Unknown(
                "Codex app-server request timed out".into(),
            )),
        };
        if matches!(&result, Err(StdioRequestError::Unknown(_))) {
            self.poison();
        }
        result
    }

    pub async fn notify(
        &mut self,
        method: &str,
        params: Value,
    ) -> std::result::Result<(), StdioRequestError> {
        if self.unusable {
            return Err(StdioRequestError::Unknown(
                "Codex app-server stream is no longer synchronized".into(),
            ));
        }
        if method.trim().is_empty() || method.len() > 200 || method.chars().any(char::is_control) {
            return Err(StdioRequestError::NotSent(
                "Invalid app-server method".into(),
            ));
        }
        let mut bytes = serde_json::to_vec(&json!({"method":method,"params":params}))
            .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(StdioRequestError::NotSent(
                "app-server notification exceeds the message limit".into(),
            ));
        }
        bytes.push(b'\n');
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| StdioRequestError::NotSent("Codex app-server input is closed".into()))?;
        let result = match timeout(self.request_timeout, async {
            input
                .write_all(&bytes)
                .await
                .map_err(|error| StdioRequestError::Unknown(error.to_string()))?;
            input
                .flush()
                .await
                .map_err(|error| StdioRequestError::Unknown(error.to_string()))?;
            Ok(())
        })
        .await
        {
            Ok(result) => result,
            Err(_) => Err(StdioRequestError::Unknown(
                "Codex app-server notification timed out".into(),
            )),
        };
        if matches!(&result, Err(StdioRequestError::Unknown(_))) {
            self.poison();
        }
        result
    }

    fn poison(&mut self) {
        self.unusable = true;
        self.input.take();
    }

    pub async fn close(mut self) -> std::result::Result<(), StdioRequestError> {
        self.input.take();
        match timeout(self.exit_timeout, self.child.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(Ok(status)) => Err(StdioRequestError::Unknown(format!(
                "Codex app-server exited with status {status}"
            ))),
            Ok(Err(error)) => Err(StdioRequestError::Unknown(error.to_string())),
            Err(_) => {
                let _ = self.child.kill().await;
                let _ = self.child.wait().await;
                Err(StdioRequestError::Unknown(
                    "Codex app-server did not exit after stdin closed".into(),
                ))
            }
        }
    }
}

fn canonical_directory(path: &Path) -> std::result::Result<std::path::PathBuf, String> {
    if !path.is_absolute() {
        return Err("Codex data and project directories must be absolute".into());
    }
    let path = path
        .canonicalize()
        .map_err(|error| format!("Codex directory is unavailable: {error}"))?;
    if !path.is_dir() {
        return Err("Codex data and project paths must be directories".into());
    }
    Ok(path)
}

async fn read_message(
    output: &mut BufReader<Box<dyn AsyncRead + Send + Unpin>>,
) -> std::result::Result<Option<Value>, String> {
    let mut bytes = Vec::with_capacity(4096);
    loop {
        let (chunk, complete) = {
            let available = output.fill_buf().await.map_err(|error| error.to_string())?;
            if available.is_empty() {
                if bytes.is_empty() {
                    return Ok(None);
                }
                return Err("Codex app-server closed during a JSON-RPC message".into());
            }
            let length = available
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(available.len(), |index| index + 1);
            if bytes.len().saturating_add(length) > MAX_MESSAGE_BYTES {
                return Err("Codex app-server message exceeds the size limit".into());
            }
            let complete = available.get(length.saturating_sub(1)) == Some(&b'\n');
            (available[..length].to_vec(), complete)
        };
        let length = chunk.len();
        bytes.extend_from_slice(&chunk);
        output.consume(length);
        if complete {
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            let message = serde_json::from_slice(&bytes)
                .map_err(|error| format!("Invalid Codex app-server JSON-RPC message: {error}"))?;
            return Ok(Some(message));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};
    use tempfile::tempdir;

    #[test]
    #[ignore]
    fn fake_stdio_helper() {
        if let Err(error) = fake_stdio_server() {
            eprintln!("fake Codex stdio server failed: {error}");
            std::process::exit(71);
        }
    }

    fn fake_stdio_server() -> std::io::Result<()> {
        let home = std::env::var("CODEX_HOME").map_err(std::io::Error::other)?;
        let mut input = std::io::stdin().lock();
        let mut protocol = std::io::stderr().lock();
        let mut line = String::new();
        while input.read_line(&mut line)? > 0 {
            let request: Value = serde_json::from_str(&line)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            if let Some(id) = request.get("id") {
                let method = request
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if method == "initialize"
                    && request["params"]["clientInfo"]["name"] != APP_SERVER_CLIENT_NAME
                {
                    return Err(std::io::Error::other(
                        "Codex app-server client identity must preserve the session index source",
                    ));
                }
                if method == "slow" {
                    std::thread::sleep(Duration::from_millis(100));
                }
                let mut response = json!({"id":id});
                if method == "error" {
                    response["error"] = json!({"code":-32000,"message":"server error"});
                } else {
                    response["result"] = match method {
                        "server/diagnostics" => {
                            json!({"process":{"id":std::process::id()},"gauges":[]})
                        }
                        "thread/start" => {
                            json!({"thread":{"id":"00000000-0000-4000-8000-000000000201"}})
                        }
                        "thread/read" => {
                            json!({"thread":{"id":"00000000-0000-4000-8000-000000000201"}})
                        }
                        _ => json!({"codexHome":home,"userAgent":"fixture/0.180.0"}),
                    };
                }
                writeln!(protocol, "{response}")?;
                protocol.flush()?;
            }
            line.clear();
        }
        Ok(())
    }

    async fn spawn_fake_stdio(home: &Path, cwd: &Path, timeout: Duration) -> StdioAppServer {
        let executable = std::env::current_exe().unwrap();
        let arguments = [
            OsStr::new("--exact"),
            OsStr::new("app_server_stdio::tests::fake_stdio_helper"),
            OsStr::new("--ignored"),
            OsStr::new("--quiet"),
        ];
        StdioAppServer::spawn_command(executable.as_os_str(), &arguments, home, cwd, timeout, true)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn stdio_request_round_trip_and_eof_close_are_real() {
        let folder = tempdir().unwrap();
        let home = folder.path().join("codex");
        let cwd = folder.path().join("project");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let mut server = spawn_fake_stdio(&home, &cwd, Duration::from_secs(3)).await;
        server.notify("initialized", json!({})).await.unwrap();
        let response = server
            .request("thread/start", json!({"cwd":cwd}))
            .await
            .unwrap();
        assert_eq!(
            response["thread"]["id"],
            "00000000-0000-4000-8000-000000000201"
        );
        assert!(server.close().await.is_ok());
    }

    #[tokio::test]
    async fn launch_preserves_the_indexed_desktop_origin_and_verifies_home() {
        let folder = tempdir().unwrap();
        let home = folder.path().join("codex");
        let cwd = folder.path().join("project");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let executable = std::env::current_exe().unwrap();
        let arguments = [
            OsStr::new("--exact"),
            OsStr::new("app_server_stdio::tests::fake_stdio_helper"),
            OsStr::new("--ignored"),
            OsStr::new("--quiet"),
        ];
        let server = StdioAppServer::launch_command(
            executable.as_os_str(),
            &arguments,
            &home,
            &cwd,
            Duration::from_secs(3),
            true,
        )
        .await
        .unwrap();
        assert_eq!(
            server.server_info()["codexHome"],
            home.canonicalize().unwrap().to_string_lossy().as_ref()
        );
        assert!(server.close().await.is_ok());
    }

    #[tokio::test]
    async fn server_error_is_unknown_and_poisons_the_stream() {
        let folder = tempdir().unwrap();
        let home = folder.path().join("codex");
        let cwd = folder.path().join("project");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let mut server = spawn_fake_stdio(&home, &cwd, Duration::from_secs(3)).await;

        assert!(matches!(
            server.request("error", json!({})).await,
            Err(StdioRequestError::Unknown(_))
        ));
        assert!(server.unusable);
        assert!(matches!(
            server.request("thread/start", json!({})).await,
            Err(StdioRequestError::Unknown(_))
        ));
        assert_eq!(server.next_id, 2);
        assert!(server.close().await.is_ok());
    }

    #[tokio::test]
    async fn request_timeout_poisons_the_stream_before_any_reuse() {
        let folder = tempdir().unwrap();
        let home = folder.path().join("codex");
        let cwd = folder.path().join("project");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let mut server = spawn_fake_stdio(&home, &cwd, Duration::from_millis(20)).await;

        assert!(matches!(
            server.request("slow", json!({})).await,
            Err(StdioRequestError::Unknown(_))
        ));
        assert!(server.unusable);
        assert!(matches!(
            server.request("thread/start", json!({})).await,
            Err(StdioRequestError::Unknown(_))
        ));
        assert_eq!(server.next_id, 2);
        assert!(server.close().await.is_ok());
    }
}
