//! Native PTY owned by a single helper connection, independent of HTTP.
use super::{InputReceipts, Output, complete_path, validate_dimensions};
use anyhow::{Context, Result, ensure};
use bridge_domain::terminal::{Action, Reply, State as TerminalState};
use bridge_platform::terminal::{Login, Master, Shell};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{sync::Notify, task::spawn_blocking, time::timeout};

struct State {
    output: Output,
    running: bool,
    exit_code: Option<i32>,
    message: &'static str,
    touched: Instant,
}
struct Writer {
    master: Arc<Master>,
    receipts: InputReceipts,
}
pub struct Session {
    cwd: PathBuf,
    shell: PathBuf,
    state: Mutex<State>,
    writer: Mutex<Option<Writer>>,
    closing: AtomicBool,
    changed: Notify,
}
impl Session {
    pub fn open(login: Login, cwd: PathBuf, cols: u16, rows: u16) -> Result<Arc<Self>> {
        validate_dimensions(cols, rows)?;
        let (shell, master) = Shell::open(&login, &cwd, cols, rows)?;
        let master = Arc::new(master);
        let session = Arc::new(Self {
            cwd,
            shell: login.shell,
            state: Mutex::new(State {
                output: Output::default(),
                running: true,
                exit_code: None,
                message: "",
                touched: Instant::now(),
            }),
            writer: Mutex::new(Some(Writer {
                master: master.clone(),
                receipts: InputReceipts::default(),
            })),
            closing: AtomicBool::new(false),
            changed: Notify::new(),
        });
        let worker = session.clone();
        std::thread::Builder::new()
            .name("bridge-remote-pty".into())
            .spawn(move || worker.supervise(master, shell))?;
        Ok(session)
    }
    fn supervise(&self, master: Arc<Master>, shell: Shell) {
        let mut buffer = [0u8; 32768];
        let message = loop {
            if self.closing.load(Ordering::Acquire) {
                break "终端已关闭";
            }
            if self.state.lock().unwrap().touched.elapsed() >= Duration::from_secs(3600) {
                break "终端闲置 60 分钟，已关闭";
            }
            match master.read(&mut buffer) {
                Ok(Some(0)) => break "",
                Ok(Some(n)) => {
                    self.state.lock().unwrap().output.append(&buffer[..n]);
                    self.changed.notify_waiters();
                }
                Ok(None) if shell.exited().unwrap_or(true) => break "",
                Ok(None) => (),
                Err(_) => break "终端读取失败",
            }
        };
        self.closing.store(true, Ordering::Release);
        self.writer.lock().unwrap().take();
        let code = shell.finish().ok().flatten();
        drop(master);
        let mut state = self.state.lock().unwrap();
        state.output.finish();
        state.exit_code = code;
        state.running = false;
        state.message = message;
        self.changed.notify_waiters();
    }
    pub fn cancel(&self) {
        self.closing.store(true, Ordering::Release);
    }
    pub async fn close(&self) {
        self.cancel();
        loop {
            let changed = self.changed.notified();
            if !self.state.lock().unwrap().running {
                return;
            }
            changed.await;
        }
    }
    pub async fn read(&self, after: u64, wait_ms: u16) -> Result<TerminalState> {
        let changed = self.changed.notified();
        let wait = {
            let s = self.state.lock().unwrap();
            s.running && s.output.cursor() == after
        };
        if wait && wait_ms > 0 {
            let _ = timeout(Duration::from_millis(wait_ms.min(1000) as u64), changed).await;
        }
        let s = self.state.lock().unwrap();
        let mut v = s.output.read_chunk(after, 16384);
        v["cwd"] = json!(self.cwd);
        v["shell"] = json!(self.shell);
        v["running"] = json!(s.running || v["cursor"] != s.output.cursor());
        v["exitCode"] = json!(s.exit_code);
        v["message"] = json!(s.message);
        Ok(serde_json::from_value(v)?)
    }
    pub async fn execute(self: &Arc<Self>, action: Action) -> Result<Reply> {
        let session = self.clone();
        spawn_blocking(move || {
            let mut lock = session.writer.lock().unwrap();
            let writer = lock.as_mut().context("终端已关闭")?;
            ensure!(!session.closing.load(Ordering::Acquire), "终端已关闭");
            match action {
                Action::Input { input_id, data } => {
                    writer.receipts.write(input_id.as_u128(), &data, |bytes| {
                        session.state.lock().unwrap().touched = Instant::now();
                        writer.master.write(bytes)
                    })?;
                    Ok(Reply::Accepted)
                }
                Action::Resize { cols, rows } => {
                    validate_dimensions(cols, rows)?;
                    writer.master.resize(cols, rows)?;
                    Ok(Reply::Resized)
                }
                Action::Complete {
                    text,
                    selection_start,
                } => {
                    let cwd = writer.master.foreground_directory()?;
                    ensure!(
                        cwd.starts_with(session.cwd.canonicalize()?),
                        "补全目录超出终端初始目录"
                    );
                    let value: Value = complete_path(&cwd, &text, selection_start)?;
                    ensure!(
                        writer.master.foreground_directory()? == cwd,
                        "终端目录已变化"
                    );
                    Ok(Reply::Completion(serde_json::from_value(value)?))
                }
                _ => anyhow::bail!("invalid native terminal operation"),
            }
        })
        .await?
    }
}
