use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStderr, ChildStdout, Command},
    sync::{Mutex, Notify},
    task::JoinSet,
    time::{Instant, timeout},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_SECONDS: u64 = 30 * 60;
const MAX_ACTIVE: usize = 16;
const MAX_ACTIVE_PER_OWNER: usize = 4;
const MAX_RECORDED: usize = 4096;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct JobKey {
    owner: String,
    thread: Uuid,
    id: Uuid,
}

#[derive(Default)]
struct Registry {
    shutdown: bool,
    jobs: HashMap<JobKey, Arc<Job>>,
    seen: HashMap<JobKey, [u8; 32]>,
}

struct JobState {
    output: String,
    cursor: u64,
    start: u64,
    running: bool,
    exit_code: Option<i32>,
    message: String,
}

struct Job {
    state: Mutex<JobState>,
    stop: CancellationToken,
    changed: Notify,
    created: Instant,
}

#[derive(Default)]
pub struct Commands {
    registry: Mutex<Registry>,
    cancelled: CancellationToken,
    shell: Option<std::path::PathBuf>,
}

impl Drop for Commands {
    fn drop(&mut self) {
        self.cancelled.cancel();
    }
}

impl Commands {
    #[cfg(target_os = "linux")]
    pub fn with_shell(shell: std::path::PathBuf) -> Self {
        Self {
            shell: Some(shell),
            registry: Mutex::default(),
            cancelled: CancellationToken::new(),
        }
    }
    pub async fn revision(&self, owner: &str, thread: Uuid, id: Uuid) -> Option<u64> {
        let job = self.find(owner, thread, id).await.ok()?;
        let state = job.state.lock().await;
        Some(state.cursor.wrapping_mul(2) | u64::from(state.running))
    }

    pub async fn start(
        &self,
        owner: &str,
        thread: Uuid,
        id: Uuid,
        root: &Path,
        command: &str,
        authorized: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Result<Value> {
        ensure!(!id.is_nil(), "终端执行编号无效");
        ensure!(
            bridge_domain::terminal::valid_command(command),
            "请输入有效命令（最多 16,000 字符）"
        );
        ensure!(root.is_absolute() && root.is_dir(), "聊天项目目录不可用");
        let key = JobKey {
            owner: owner.to_owned(),
            thread,
            id,
        };
        let mut hasher = Sha256::new();
        hasher.update(root.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(command.as_bytes());
        let digest: [u8; 32] = hasher.finalize().into();
        let mut registry = self.registry.lock().await;
        ensure!(!registry.shutdown && authorized(owner), "终端入口已关闭");
        if let Some(previous) = registry.seen.get(&key) {
            ensure!(previous == &digest, "执行编号已用于另一条命令");
            let Some(job) = registry.jobs.get(&key) else {
                bail!("此命令记录已过期，不会重复执行")
            };
            return Ok(job.read(0, 0).await);
        }
        ensure!(
            registry.seen.len() < MAX_RECORDED,
            "本次网关的命令记录已满，请重启网关后继续"
        );
        let mut active = 0;
        let mut owner_active = 0;
        for (existing, job) in &registry.jobs {
            if job.is_running().await {
                active += 1;
                if existing.owner == owner {
                    owner_active += 1;
                }
            }
        }
        ensure!(
            active < MAX_ACTIVE && owner_active < MAX_ACTIVE_PER_OWNER,
            "请先停止或等待正在运行的命令"
        );
        ensure!(authorized(owner), "终端入口已关闭");
        let (child, stdout, stderr) = spawn_command(root, command, self.shell.as_deref())?;
        let job = Arc::new(Job {
            state: Mutex::new(JobState {
                output: String::new(),
                cursor: 0,
                start: 0,
                running: true,
                exit_code: None,
                message: String::new(),
            }),
            stop: CancellationToken::new(),
            changed: Notify::new(),
            created: Instant::now(),
        });
        let mut readers = JoinSet::new();
        readers.spawn(read_stream(job.clone(), stdout));
        readers.spawn(read_stream(job.clone(), stderr));
        let cancelled = self.cancelled.clone();
        tokio::spawn(
            job.clone()
                .supervise(child, readers, key.owner.clone(), move |owner| {
                    !cancelled.is_cancelled() && authorized(owner)
                }),
        );
        registry.seen.insert(key.clone(), digest);
        registry.jobs.insert(key, job.clone());
        registry
            .jobs
            .retain(|_, value| value.created.elapsed() < Duration::from_secs(MAX_SECONDS + 300));
        Ok(job.read(0, 0).await)
    }

    pub async fn read(
        &self,
        owner: &str,
        thread: Uuid,
        id: Uuid,
        after: u64,
        wait_ms: u64,
    ) -> Result<Value> {
        let job = self.find(owner, thread, id).await?;
        Ok(job.read(after, wait_ms.min(1000)).await)
    }

    pub async fn stop(&self, owner: &str, thread: Uuid, id: Uuid) -> Result<Value> {
        let job = self.find(owner, thread, id).await?;
        job.stop.cancel();
        job.wait_finished().await;
        Ok(job.read(0, 0).await)
    }

    pub async fn stop_all(&self, shutdown: bool) {
        let jobs: Vec<_> = {
            let mut registry = self.registry.lock().await;
            registry.shutdown |= shutdown;
            registry.jobs.values().cloned().collect()
        };
        for job in &jobs {
            job.stop.cancel();
        }
        for job in jobs {
            job.wait_finished().await;
        }
        if !shutdown {
            // Disabling this entry also revokes access to previous output. The
            // seen digests still prevent old commands from being restarted.
            self.registry.lock().await.jobs.clear();
        }
    }

    pub async fn shutdown(&self) {
        self.stop_all(true).await;
    }

    async fn find(&self, owner: &str, thread: Uuid, id: Uuid) -> Result<Arc<Job>> {
        self.registry
            .lock()
            .await
            .jobs
            .get(&JobKey {
                owner: owner.to_owned(),
                thread,
                id,
            })
            .cloned()
            .context("命令不存在或不属于当前登录；网关重启后记录会清除")
    }
}

async fn read_stream(job: Arc<Job>, mut stream: impl tokio::io::AsyncRead + Unpin) {
    let mut buffer = [0u8; 8192];
    let mut pending = Vec::new();
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) => break,
            Ok(size) => {
                let text = decode_pending(&mut pending, &buffer[..size]);
                if !text.is_empty() {
                    job.append(&text).await;
                }
            }
            Err(_) => {
                job.state.lock().await.message = "命令输出读取失败".into();
                break;
            }
        }
    }
    let text = finish_pending(&mut pending);
    if !text.is_empty() {
        job.append(&text).await;
    }
}

async fn terminate(child: &mut Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id()
        && matches!(child.try_wait(), Ok(None))
    {
        let mut command = Command::new("taskkill");
        command
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .kill_on_drop(true)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = timeout(Duration::from_secs(5), command.status()).await;
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // This is the unreaped leader of the process group created below.
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
    }
    let _ = child.start_kill();
}

impl Job {
    async fn supervise(
        self: Arc<Self>,
        mut child: Child,
        mut readers: JoinSet<()>,
        owner: String,
        authorized: impl Fn(&str) -> bool,
    ) {
        // Descendants may still hold a pipe after the shell exits. Keep its
        // PID reserved until EOF or cancellation, even in that case.
        let reason = tokio::select! {
            status = async {
                while readers.join_next().await.is_some() {}
                child.wait().await
            } => Ok(status),
            _ = self.stop.cancelled() => Err("已停止"),
            _ = tokio::time::sleep(Duration::from_secs(MAX_SECONDS)) => Err("命令已达到 30 分钟运行上限"),
            _ = async {
                while authorized(&owner) {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            } => Err("终端入口已关闭"),
        };
        drop(authorized);
        let status = match reason {
            Ok(status) => status,
            Err(message) => {
                terminate(&mut child).await;
                let status = child.wait().await;
                // A detached process may keep a pipe open beyond the group's lifetime.
                if timeout(Duration::from_secs(1), async {
                    while readers.join_next().await.is_some() {}
                })
                .await
                .is_err()
                {
                    readers.shutdown().await;
                }
                self.state.lock().await.message = message.into();
                status
            }
        };
        let mut state = self.state.lock().await;
        state.running = false;
        state.exit_code = status.ok().and_then(|value| value.code());
        if state.message.is_empty() && state.exit_code.is_none() {
            state.message = "命令未返回退出码".into();
        }
        drop(state);
        self.changed.notify_waiters();
    }

    async fn wait_finished(&self) {
        loop {
            let notified = self.changed.notified();
            if !self.is_running().await {
                return;
            }
            notified.await;
        }
    }

    async fn is_running(&self) -> bool {
        self.state.lock().await.running
    }

    async fn append(&self, text: &str) {
        let mut state = self.state.lock().await;
        state.output.push_str(text);
        state.cursor += text.chars().count() as u64;
        trim_output(&mut state);
        drop(state);
        self.changed.notify_waiters();
    }

    async fn read(&self, after: u64, wait_ms: u64) -> Value {
        let notified = self.changed.notified();
        let ready = {
            let state = self.state.lock().await;
            state.cursor != after || !state.running
        };
        if !ready && wait_ms > 0 {
            let _ = timeout(Duration::from_millis(wait_ms), notified).await;
        }
        let state = self.state.lock().await;
        let reset = after < state.start || after > state.cursor;
        let offset = if reset {
            0
        } else {
            (after - state.start) as usize
        };
        let output = if reset || offset == 0 {
            state.output.clone()
        } else if after == state.cursor {
            String::new()
        } else {
            state
                .output
                .char_indices()
                .nth(offset)
                .map_or_else(String::new, |(index, _)| state.output[index..].to_owned())
        };
        json!({"output":output,"cursor":state.cursor,"truncated":state.start > 0,"reset":reset,"running":state.running,"exitCode":state.exit_code,"message":state.message})
    }
}

fn decode_pending(pending: &mut Vec<u8>, bytes: &[u8]) -> String {
    pending.extend_from_slice(bytes);
    let mut text = String::new();
    let mut consumed = 0;
    for chunk in pending.utf8_chunks() {
        text.push_str(chunk.valid());
        consumed += chunk.valid().len();
        if !chunk.invalid().is_empty() {
            if std::str::from_utf8(&pending[consumed..])
                .is_err_and(|error| error.error_len().is_none())
            {
                break;
            }
            text.push('�');
            consumed += chunk.invalid().len();
        }
    }
    pending.drain(..consumed);
    text
}

fn finish_pending(pending: &mut Vec<u8>) -> String {
    if pending.is_empty() {
        String::new()
    } else {
        pending.clear();
        "�".into()
    }
}

fn trim_output(state: &mut JobState) {
    if state.output.len() > MAX_OUTPUT_BYTES {
        let cut = (state.output.len() - MAX_OUTPUT_BYTES).min(state.output.len());
        let cut = state.output.ceil_char_boundary(cut);
        state.start += state.output[..cut].chars().count() as u64;
        state.output.drain(..cut);
    }
}

#[cfg(windows)]
fn spawn_command(
    root: &Path,
    command: &str,
    _shell: Option<&Path>,
) -> Result<(Child, ChildStdout, ChildStderr)> {
    let mut process = Command::new(std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()));
    process.kill_on_drop(true);
    process.args(["/d", "/s", "/c", command]);
    process
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process
        .env("TERM", "dumb")
        .env("NO_COLOR", "1")
        .env("PYTHONUNBUFFERED", "1");
    let mut child = process.spawn().context("无法启动命令")?;
    let stdout = child.stdout.take().context("命令输出不可用")?;
    let stderr = child.stderr.take().context("命令错误输出不可用")?;
    Ok((child, stdout, stderr))
}

#[cfg(not(windows))]
fn spawn_command(
    root: &Path,
    command: &str,
    shell: Option<&Path>,
) -> Result<(Child, ChildStdout, ChildStderr)> {
    let shell = shell
        .map(|path| path.as_os_str().to_owned())
        .or_else(|| std::env::var_os("SHELL"))
        .unwrap_or_else(|| "/bin/sh".into());
    ensure!(
        Path::new(&shell).is_absolute(),
        "系统默认 shell 不可执行，请在电脑上检查登录 shell 设置"
    );
    let mut process = Command::new(shell);
    process.kill_on_drop(true);
    process
        .args(["-c", command])
        .current_dir(root)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process
        .env("TERM", "dumb")
        .env("NO_COLOR", "1")
        .env("PYTHONUNBUFFERED", "1");
    let mut child = process.spawn().context("无法启动命令")?;
    let stdout = child.stdout.take().context("命令输出不可用")?;
    let stderr = child.stderr.take().context("命令错误输出不可用")?;
    Ok((child, stdout, stderr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn command_receipts_are_idempotent_and_output_is_bounded() -> Result<()> {
        let root = tempfile::tempdir()?;
        let manager = Commands::default();
        let id = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let command = if cfg!(windows) {
            "echo hello"
        } else {
            "printf hello"
        };
        let first = manager
            .start("owner", thread, id, root.path(), command, |_| true)
            .await?;
        let second = manager
            .start("owner", thread, id, root.path(), command, |_| true)
            .await?;
        assert_eq!(first["cursor"], second["cursor"]);
        let changed = manager
            .start("owner", thread, id, root.path(), "echo changed", |_| true)
            .await;
        assert!(
            changed.is_err(),
            "a command id cannot be reused for different bytes"
        );
        assert_eq!(first["running"], true);
        Ok(())
    }

    #[tokio::test]
    async fn command_output_can_be_read_after_process_exit() -> Result<()> {
        let root = tempfile::tempdir()?;
        let manager = Commands::default();
        let thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        let command = if cfg!(windows) {
            "echo hello & echo error 1>&2"
        } else {
            "printf hello; printf error >&2"
        };
        manager
            .start("owner", thread, id, root.path(), command, |_| true)
            .await?;
        let mut result = manager.read("owner", thread, id, 0, 1000).await?;
        for _ in 0..20 {
            if result["running"] == false {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            result = manager.read("owner", thread, id, 0, 1000).await?;
        }
        assert!(
            result["output"]
                .as_str()
                .unwrap_or_default()
                .contains("hello")
        );
        assert!(
            result["output"]
                .as_str()
                .unwrap_or_default()
                .contains("error"),
            "result={result:?}"
        );
        assert_eq!(result["running"], false);
        manager.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn stop_and_shutdown_interrupt_the_waiter_and_preserve_output() -> Result<()> {
        let root = tempfile::tempdir()?;
        let manager = Commands::default();
        let thread = Uuid::new_v4();
        let command = if cfg!(windows) {
            "echo ready & ping.exe -n 31 127.0.0.1 >nul"
        } else {
            "printf ready; sleep 30 & wait"
        };
        for shutdown in [false, true] {
            let id = Uuid::new_v4();
            manager
                .start("owner", thread, id, root.path(), command, |_| true)
                .await?;
            let started = timeout(Duration::from_secs(10), async {
                loop {
                    let state = manager.read("owner", thread, id, 0, 1000).await?;
                    if state["output"].as_str().unwrap().contains("ready")
                        || state["running"] == false
                    {
                        return Ok::<_, anyhow::Error>(state);
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await??;
            assert!(
                started["output"].as_str().unwrap().contains("ready"),
                "{started}"
            );
            assert_eq!(started["running"], true);
            assert!(manager.stop("other", thread, id).await.is_err());
            timeout(Duration::from_secs(7), async {
                if shutdown {
                    manager.shutdown().await;
                } else {
                    let (first, second) = tokio::try_join!(
                        manager.stop("owner", thread, id),
                        manager.stop("owner", thread, id)
                    )?;
                    assert_eq!(first, second);
                }
                Ok::<_, anyhow::Error>(())
            })
            .await??;
            let stopped = manager.read("owner", thread, id, 0, 0).await?;
            assert_eq!(stopped["running"], false);
            assert_eq!(stopped["message"], "已停止");
            assert_eq!(stopped["output"], started["output"]);
        }
        assert!(
            manager
                .start(
                    "owner",
                    thread,
                    Uuid::new_v4(),
                    root.path(),
                    command,
                    |_| true
                )
                .await
                .is_err()
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn cancellation_owns_the_group_while_descendants_hold_pipes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let manager = Commands::default();
        let thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        let command = "sleep 30 & printf '%s %s' $$ $!; exit";
        manager
            .start("owner", thread, id, root.path(), command, |_| true)
            .await?;
        let started = manager.read("owner", thread, id, 0, 1000).await?;
        let (leader, child) = started["output"].as_str().unwrap().split_once(' ').unwrap();
        let stat = |pid: &str| std::fs::read_to_string(format!("/proc/{pid}/stat"));
        timeout(Duration::from_secs(2), async {
            while !stat(leader).unwrap().contains(") Z ") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        assert!(stat(child).is_ok());
        let stopped = timeout(Duration::from_secs(3), manager.stop("owner", thread, id)).await??;
        assert_eq!(stopped["running"], false);
        assert!(stat(leader).is_err());
        assert!(stat(child).ok().is_none_or(|state| state.contains(") Z ")));
        Ok(())
    }

    #[test]
    fn utf8_chunks_wait_for_a_split_character() {
        let mut pending = Vec::new();
        assert_eq!(decode_pending(&mut pending, &[0xe4]), "");
        assert_eq!(decode_pending(&mut pending, &[0xb8, 0xad]), "中");
        assert!(pending.is_empty());
        assert_eq!(finish_pending(&mut pending), "");
    }
}
