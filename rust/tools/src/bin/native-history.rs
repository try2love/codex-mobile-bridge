//! Read-only Codex native history probe; never resumes, writes, or attaches a thread.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const PAGE_METHODS: [&str; 2] = ["thread/items/list", "thread/turns/list"];
const MAX_STDIO_FRAME: usize = 32 * 1024 * 1024;
const MAX_IPC_REQUEST: usize = 64 * 1024 * 1024;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_params(method: &str, params: &Value) -> Result<Value> {
    ensure!(
        matches!(
            method,
            "thread/turns/list" | "thread/items/list" | "thread/read" | "thread/loaded/list"
        ),
        "Only explicit history reads are allowed"
    );
    let obj = params
        .as_object()
        .context("Read parameters must be an object")?;
    let allowed: &[&str] = match method {
        "thread/loaded/list" => &[],
        "thread/read" => {
            ensure!(
                obj.get("includeTurns") == Some(&Value::Bool(false)),
                "Full-history reads are not allowed"
            );
            &["threadId", "includeTurns"]
        }
        _ => &[
            "threadId",
            "cursor",
            "limit",
            "sortDirection",
            "turnId",
            "itemsView",
        ],
    };
    ensure!(
        obj.keys().all(|k| allowed.contains(&k.as_str())),
        "Unexpected read parameter"
    );
    if method != "thread/loaded/list" {
        ensure!(
            obj.get("threadId")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty()),
            "A thread identity is required"
        );
    }
    if PAGE_METHODS.contains(&method) {
        let limit = obj
            .get("limit")
            .and_then(Value::as_i64)
            .filter(|&n| (1..=100).contains(&n))
            .context("Explicit bounded page size is required")?;
        let _ = limit;
        ensure!(
            matches!(
                obj.get("sortDirection").and_then(Value::as_str),
                Some("asc" | "desc")
            ),
            "Explicit page direction is required"
        );
        if method == "thread/turns/list" {
            ensure!(
                obj.get("itemsView").and_then(Value::as_str) == Some("notLoaded"),
                "Turns must omit bodies; fetch items separately"
            );
        }
    }
    Ok(params.clone())
}

fn validate_ipc_outbound(message: &Value) -> Result<String> {
    let obj = message.as_object().context("invalid IPC message")?;
    if let Some(method) = obj.get("method").and_then(Value::as_str) {
        if PAGE_METHODS.contains(&method) {
            let params = obj.get("params").context("missing IPC params")?;
            read_params(method, params)?;
        } else if method == "thread-follower-read-model-settings" {
            let params = obj
                .get("params")
                .and_then(Value::as_object)
                .context("A single conversation identity is required")?;
            ensure!(
                params.len() == 1
                    && params
                        .get("conversationId")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty()),
                "A single conversation identity is required"
            );
        } else {
            ensure!(
                matches!(
                    method,
                    "initialize" | "thread-owner-discovery" | "thread-stream-following-changed"
                ),
                "IPC operation is outside the read-only experiment"
            );
        }
        return Ok(method.to_owned());
    }
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or_default();
    ensure!(
        kind == "client-discovery-response",
        "IPC operation is outside the read-only experiment"
    );
    Ok(kind.to_owned())
}

#[derive(Clone, Debug)]
struct FrameTiming {
    bytes: usize,
    transfer_seconds: f64,
    received_at: Instant,
}

struct SnapshotObserver {
    target: Option<String>,
    started: Instant,
    last_frame: Option<FrameTiming>,
    result: Option<Value>,
}

impl SnapshotObserver {
    fn new() -> Self {
        Self {
            target: None,
            started: Instant::now(),
            last_frame: None,
            result: None,
        }
    }

    fn event(&mut self, message: &Value) {
        let Some(target) = self.target.as_deref() else {
            return;
        };
        if message.get("method").and_then(Value::as_str) != Some("thread-stream-state-changed") {
            return;
        }
        let Some(params) = message.get("params").and_then(Value::as_object) else {
            return;
        };
        if params.get("conversationId").and_then(Value::as_str) != Some(target) {
            return;
        }
        let Some(change) = params.get("change").and_then(Value::as_object) else {
            return;
        };
        if change.get("type").and_then(Value::as_str) != Some("snapshot") {
            return;
        }
        let Some(snapshot) = change.get("conversationState").and_then(Value::as_object) else {
            return;
        };
        if snapshot.get("id").and_then(Value::as_str) != Some(target) {
            return;
        }
        let Some(source_client) = message.get("sourceClientId").and_then(Value::as_str) else {
            return;
        };
        let mut keys: Vec<String> = snapshot.keys().cloned().collect();
        keys.sort();
        let turns = snapshot
            .get("turns")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let mut out = Map::new();
        if let Some(frame) = &self.last_frame {
            out.insert("bytes".into(), json!(frame.bytes));
            out.insert("transferSeconds".into(), json!(frame.transfer_seconds));
            out.insert(
                "decodeAndDispatchSeconds".into(),
                json!(frame.received_at.elapsed().as_secs_f64()),
            );
        }
        out.insert(
            "subscribeToDecodedSeconds".into(),
            json!(self.started.elapsed().as_secs_f64()),
        );
        out.insert(
            "ownerHash".into(),
            json!(hex::encode(Sha256::digest(source_client.as_bytes()))),
        );
        out.insert(
            "revision".into(),
            change.get("revision").cloned().unwrap_or(Value::Null),
        );
        out.insert("stateKeys".into(), json!(keys));
        out.insert("turns".into(), json!(turns));
        self.result = Some(Value::Object(out));
    }
}

trait IpcTransport {
    fn request(
        &mut self,
        method: &str,
        params: Value,
        target: Option<&str>,
        timeout: Duration,
    ) -> Result<Value>;
    fn follow(&mut self, thread_id: &str, owner: &str, enabled: bool) -> Result<()>;
}

fn measure_settings_with(
    ipc: &mut dyn IpcTransport,
    thread_id: &str,
    owner: &str,
) -> Result<Value> {
    let start = Instant::now();
    let reply = ipc.request(
        "thread-follower-read-model-settings",
        json!({"conversationId": thread_id}),
        Some(owner),
        Duration::from_secs(15),
    )?;
    let bytes = serde_json::to_vec(&reply)?.len();
    let mut keys: Vec<String> = reply
        .get("result")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    Ok(json!({
        "seconds": start.elapsed().as_secs_f64(),
        "bytes": bytes,
        "resultKeys": keys,
    }))
}

trait PageReader {
    fn request(&mut self, method: &str, params: Value) -> Result<Value>;
}

fn stored_pages(reader: &mut dyn PageReader, thread_id: &str) -> Result<Value> {
    let meta = reader.request(
        "thread/read",
        json!({"threadId": thread_id, "includeTurns": false}),
    )?;
    let actual_id = meta
        .get("thread")
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str);
    ensure!(
        actual_id == Some(thread_id),
        "Native thread identity mismatch"
    );

    let turns = reader.request(
        "thread/turns/list",
        json!({
            "threadId": thread_id,
            "limit": 2,
            "itemsView": "notLoaded",
            "sortDirection": "desc",
        }),
    )?;
    let turn_count = turns
        .get("data")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);

    let mut pages = Vec::new();
    let mut cursor: Option<Value> = None;
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();

    for _ in 0..2 {
        let mut params = Map::from_iter([
            ("threadId".into(), json!(thread_id)),
            ("limit".into(), json!(20)),
            ("sortDirection".into(), json!("desc")),
        ]);
        if let Some(c) = &cursor {
            params.insert("cursor".into(), c.clone());
        }
        let page = reader.request("thread/items/list", Value::Object(params))?;
        let data = page
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut count = 0usize;
        for row in &data {
            let turn_id = row
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let item_id = row
                .get("item")
                .and_then(|i| i.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let pair = (turn_id, item_id);
            ensure!(seen.insert(pair), "Native pages overlap");
            count += 1;
        }
        let next_cursor = page.get("nextCursor").filter(|v| !v.is_null()).cloned();
        pages.push(json!({
            "items": count,
            "hasMore": next_cursor.is_some(),
        }));
        let Some(next) = next_cursor else {
            break;
        };
        ensure!(
            Some(&next) != cursor.as_ref(),
            "Native pagination cursor did not advance"
        );
        cursor = Some(next);
    }

    Ok(json!({
        "turnCount": turn_count,
        "pages": pages,
    }))
}

fn verify_isolated_home(root: &Path, home: &Path) -> Result<PathBuf> {
    let tmp_canon = fs::canonicalize(root.join(".tmp"))
        .context("An isolated history copy under project .tmp is required")?;
    let resolved = fs::canonicalize(home)
        .context("An isolated history copy under project .tmp is required")?;
    ensure!(
        resolved.starts_with(&tmp_canon) && resolved.join(".history-probe-copy").is_file(),
        "An isolated history copy under project .tmp is required"
    );
    Ok(resolved)
}

enum StdioEvent {
    Frame(Value, usize, f64),
    Error(String),
    Closed,
}

struct StoredReader {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<StdioEvent>,
    counter: u64,
    pub start_seconds: f64,
    pub metrics: Vec<Value>,
}

impl StoredReader {
    fn launch(root: &Path, executable: &Path, home: &Path) -> Result<Self> {
        let isolated_home = verify_isolated_home(root, home)?;
        let started = Instant::now();
        let mut cmd = Command::new(executable);
        cmd.args(["app-server", "--listen", "stdio://"])
            .current_dir(&isolated_home)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in [
            "PATH",
            "HOME",
            "USER",
            "LOGNAME",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TMPDIR",
            "TEMP",
            "TMP",
            "SYSTEMROOT",
            "WINDIR",
            "COMSPEC",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            if let Some(val) = env::var_os(key) {
                cmd.env(key, val);
            }
        }
        cmd.env("CODEX_HOME", &isolated_home);
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().context("missing child stdin")?;
        let stdout = child.stdout.take().context("missing child stdout")?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || Self::reader_loop(stdout, tx));

        let mut reader = Self {
            child,
            stdin: Some(stdin),
            rx,
            counter: 0,
            start_seconds: 0.0,
            metrics: Vec::new(),
        };
        if let Err(err) = reader.initialize(started) {
            reader.close();
            return Err(err);
        }
        Ok(reader)
    }

    fn initialize(&mut self, started: Instant) -> Result<()> {
        self.raw_request(
            "initialize",
            json!({
                "clientInfo": {"name": "history_readonly_probe", "version": "0.1"},
                "capabilities": {"experimentalApi": true},
            }),
        )?;
        let stdin = self.stdin.as_mut().context("closed stdin")?;
        stdin.write_all(b"{\"method\":\"initialized\"}\n")?;
        stdin.flush()?;
        self.start_seconds = started.elapsed().as_secs_f64();
        Ok(())
    }

    fn reader_loop(stdout: impl Read, tx: Sender<StdioEvent>) {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = Vec::new();
            match reader
                .by_ref()
                .take(MAX_STDIO_FRAME as u64 + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) => break,
                Ok(_) if line.len() > MAX_STDIO_FRAME => {
                    let _ = tx.send(StdioEvent::Error(
                        "Native response exceeds probe budget".into(),
                    ));
                    return;
                }
                Ok(size) => {
                    let decode_start = Instant::now();
                    match serde_json::from_slice::<Value>(&line) {
                        Ok(val) => {
                            let _ = tx.send(StdioEvent::Frame(
                                val,
                                size,
                                decode_start.elapsed().as_secs_f64(),
                            ));
                        }
                        Err(err) => {
                            let _ = tx.send(StdioEvent::Error(err.to_string()));
                            return;
                        }
                    }
                }
                Err(err) => {
                    let _ = tx.send(StdioEvent::Error(err.to_string()));
                    return;
                }
            }
        }
        let _ = tx.send(StdioEvent::Closed);
    }

    fn raw_request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.counter += 1;
        let id = self.counter;
        let start = Instant::now();
        let payload = serde_json::to_vec(&json!({
            "id": id,
            "method": method,
            "params": params,
        }))?;
        let stdin = self.stdin.as_mut().context("Native reader closed")?;
        stdin.write_all(&payload)?;
        stdin.write_all(b"\n")?;
        stdin.flush()?;

        let deadline = start + Duration::from_secs(30);
        loop {
            let now = Instant::now();
            ensure!(now < deadline, "Native read timed out");
            match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(now))
            {
                Ok(StdioEvent::Frame(val, size, decode)) => {
                    if val.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    let mut metric = json!({
                        "method": method,
                        "bytes": size,
                        "seconds": start.elapsed().as_secs_f64(),
                        "decodeSeconds": decode,
                    });
                    if let Some(err) = val.get("error") {
                        metric["error"] = err.clone();
                        self.metrics.push(metric);
                        bail!("{}", serde_json::to_string(err)?);
                    }
                    self.metrics.push(metric);
                    return Ok(val.get("result").cloned().unwrap_or_else(|| json!({})));
                }
                Ok(StdioEvent::Error(msg)) => bail!("{msg}"),
                Ok(StdioEvent::Closed) => bail!("Native reader closed"),
                Err(_) => bail!("Native read timed out"),
            }
        }
    }

    fn close(&mut self) {
        self.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl PageReader for StoredReader {
    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let checked = read_params(method, &params)?;
        self.raw_request(method, checked)
    }
}

impl Drop for StoredReader {
    fn drop(&mut self) {
        self.close();
    }
}

struct LiveIpc {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    responses: Receiver<(String, Value)>,
    observer: Arc<Mutex<SnapshotObserver>>,
    snapshot_rx: Receiver<()>,
    client_id: Option<String>,
    pub sent: Vec<String>,
}

impl LiveIpc {
    fn connect(path: &Path) -> Result<Self> {
        let (reader, writer) = open_ipc_stream(path)?;
        let writer = Arc::new(Mutex::new(writer));
        let writer_for_reader = Arc::clone(&writer);
        let observer = Arc::new(Mutex::new(SnapshotObserver::new()));
        let observer_for_reader = Arc::clone(&observer);
        let (resp_tx, resp_rx) = mpsc::channel();
        let (snap_tx, snap_rx) = mpsc::channel();
        let client_id_shared = Arc::new(Mutex::new(Option::<String>::None));
        let client_id_reader = Arc::clone(&client_id_shared);

        thread::spawn(move || {
            Self::read_loop(
                reader,
                writer_for_reader,
                observer_for_reader,
                client_id_reader,
                resp_tx,
                snap_tx,
            )
        });

        let mut ipc = Self {
            writer,
            responses: resp_rx,
            observer,
            snapshot_rx: snap_rx,
            client_id: None,
            sent: Vec::new(),
        };
        let init = ipc.request(
            "initialize",
            json!({"clientType": "codex-mobile-bridge"}),
            None,
            Duration::from_secs(5),
        )?;
        let cid = init["result"]["clientId"]
            .as_str()
            .context("missing clientId in IPC initialize")?
            .to_owned();
        *client_id_shared.lock().unwrap() = Some(cid.clone());
        ipc.client_id = Some(cid);
        Ok(ipc)
    }

    fn read_exact_bytes(reader: &mut dyn Read, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        Ok(buf)
    }

    fn read_loop(
        mut reader: Box<dyn Read + Send>,
        writer: Arc<Mutex<Box<dyn Write + Send>>>,
        observer: Arc<Mutex<SnapshotObserver>>,
        client_id: Arc<Mutex<Option<String>>>,
        resp_tx: Sender<(String, Value)>,
        snap_tx: Sender<()>,
    ) {
        loop {
            let Ok(len_bytes) = Self::read_exact_bytes(&mut *reader, 4) else {
                break;
            };
            let length = u32::from_le_bytes(len_bytes.try_into().unwrap()) as usize;
            if length == 0 || length > MAX_IPC_REQUEST {
                break;
            }
            let start = Instant::now();
            let Ok(payload) = Self::read_exact_bytes(&mut *reader, length) else {
                break;
            };
            let timing = FrameTiming {
                bytes: length,
                transfer_seconds: start.elapsed().as_secs_f64(),
                received_at: Instant::now(),
            };
            let Ok(message) = serde_json::from_slice::<Value>(&payload) else {
                break;
            };
            match message.get("type").and_then(Value::as_str) {
                Some("response") => {
                    if let Some(req_id) = message.get("requestId").and_then(Value::as_str) {
                        let _ = resp_tx.send((req_id.to_owned(), message));
                    }
                }
                Some("client-discovery-request") => {
                    if let Some(req_id) = message.get("requestId") {
                        let reply = json!({
                            "type": "client-discovery-response",
                            "requestId": req_id,
                            "response": {"canHandle": false},
                        });
                        if let Ok(bytes) = serde_json::to_vec(&reply)
                            && let Ok(mut w) = writer.lock()
                        {
                            let _ = w.write_all(&(bytes.len() as u32).to_le_bytes());
                            let _ = w.write_all(&bytes);
                            let _ = w.flush();
                        }
                    }
                }
                Some("broadcast") => {
                    let allowed = match message.get("targetClientIds").and_then(Value::as_array) {
                        None => true,
                        Some(targets) if targets.is_empty() => true,
                        Some(targets) => {
                            let cid = client_id.lock().unwrap().clone();
                            cid.is_some_and(|id| targets.iter().any(|v| v.as_str() == Some(&id)))
                        }
                    };
                    if allowed && let Ok(mut obs) = observer.lock() {
                        obs.last_frame = Some(timing);
                        obs.event(&message);
                        if obs.result.is_some() {
                            let _ = snap_tx.send(());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn send(&mut self, message: &Value) -> Result<()> {
        let label = validate_ipc_outbound(message)?;
        let data = serde_json::to_vec(message)?;
        ensure!(data.len() <= MAX_IPC_REQUEST, "IPC request too large");
        self.sent.push(label);
        let mut writer = self.writer.lock().unwrap();
        writer.write_all(&(data.len() as u32).to_le_bytes())?;
        writer.write_all(&data)?;
        writer.flush()?;
        Ok(())
    }

    fn version_for(method: &str) -> Result<u64> {
        match method {
            "initialize" | "thread/turns/list" | "thread/items/list" => Ok(0),
            "thread-owner-discovery" | "thread-follower-read-model-settings" => Ok(1),
            _ => bail!("Unsupported IPC method: {method}"),
        }
    }

    fn owner(&mut self, thread_id: &str) -> Result<String> {
        let reply = self.request(
            "thread-owner-discovery",
            json!({"hostId": "local", "conversationId": thread_id}),
            None,
            Duration::from_secs(6),
        )?;
        reply["handledByClientId"]
            .as_str()
            .map(str::to_owned)
            .context("missing handledByClientId")
    }

    fn measure(&mut self, thread_id: &str, owner: &str, timeout: Duration) -> Result<Value> {
        while self.snapshot_rx.try_recv().is_ok() {}
        {
            let mut obs = self.observer.lock().unwrap();
            obs.target = Some(thread_id.to_owned());
            obs.result = None;
            obs.started = Instant::now();
        }
        let started = Instant::now();
        self.follow(thread_id, owner, true)?;
        let outcome = match self.snapshot_rx.recv_timeout(timeout) {
            Ok(()) => self
                .observer
                .lock()
                .unwrap()
                .result
                .clone()
                .unwrap_or_else(|| json!({"error": "snapshot-timeout"})),
            Err(_) => json!({
                "error": "snapshot-timeout",
                "seconds": started.elapsed().as_secs_f64(),
            }),
        };
        let _ = self.follow(thread_id, owner, false);
        self.observer.lock().unwrap().target = None;
        Ok(outcome)
    }
}

impl IpcTransport for LiveIpc {
    fn request(
        &mut self,
        method: &str,
        params: Value,
        target: Option<&str>,
        timeout: Duration,
    ) -> Result<Value> {
        let version = Self::version_for(method)?;
        let req_id = Uuid::new_v4().to_string();
        let mut msg = Map::from_iter([
            ("type".into(), json!("request")),
            ("requestId".into(), json!(req_id)),
            (
                "sourceClientId".into(),
                self.client_id.as_deref().map_or(Value::Null, |s| json!(s)),
            ),
            ("method".into(), json!(method)),
            ("version".into(), json!(version)),
            ("params".into(), params),
            ("timeoutMs".into(), json!(timeout.as_millis() as u64)),
        ]);
        if let Some(t) = target {
            msg.insert("targetClientId".into(), json!(t));
        }
        self.send(&Value::Object(msg))?;

        let deadline = Instant::now() + timeout + Duration::from_secs(1);
        loop {
            let now = Instant::now();
            ensure!(now < deadline, "IPC request timed out: {method}");
            let (id, response) = self
                .responses
                .recv_timeout(deadline.saturating_duration_since(now))
                .with_context(|| format!("IPC request timed out: {method}"))?;
            if id != req_id {
                continue;
            }
            ensure!(
                response.get("resultType").and_then(Value::as_str) == Some("success"),
                "{}",
                response
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("desktop IPC request failed")
            );
            return Ok(response);
        }
    }

    fn follow(&mut self, thread_id: &str, owner: &str, enabled: bool) -> Result<()> {
        let mut msg = Map::from_iter([
            ("type".into(), json!("broadcast")),
            (
                "sourceClientId".into(),
                self.client_id.as_deref().map_or(Value::Null, |s| json!(s)),
            ),
            ("method".into(), json!("thread-stream-following-changed")),
            ("version".into(), json!(1)),
            (
                "params".into(),
                json!({
                    "hostId": "local",
                    "conversationId": thread_id,
                    "following": enabled,
                }),
            ),
        ]);
        if !owner.is_empty() {
            msg.insert("targetClientIds".into(), json!([owner]));
        }
        self.send(&Value::Object(msg))
    }
}

fn open_ipc_stream(path: &Path) -> Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
    #[cfg(unix)]
    {
        use std::os::unix::net::UnixStream;
        let stream = UnixStream::connect(path)?;
        let clone = stream.try_clone()?;
        Ok((Box::new(stream), Box::new(clone)))
    }
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        ensure!(
            text.to_ascii_lowercase().starts_with(r"\\.\pipe\"),
            "Windows desktop IPC requires a local named pipe"
        );
        let file = fs::OpenOptions::new().read(true).write(true).open(path)?;
        let clone = file.try_clone()?;
        Ok((Box::new(file), Box::new(clone)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        bail!("Unsupported desktop IPC platform")
    }
}

fn ensure_tmp_output(root: &Path, output: &Path) -> Result<PathBuf> {
    let tmp_dir = root.join(".tmp");
    fs::create_dir_all(&tmp_dir)?;
    let tmp_canon = fs::canonicalize(&tmp_dir)?;
    let abs = std::path::absolute(output)?;
    let parent = abs.parent().context("invalid output path")?;
    fs::create_dir_all(parent)?;
    let parent_canon = fs::canonicalize(parent)?;
    ensure!(
        parent_canon.starts_with(&tmp_canon),
        "Evidence must be stored under project .tmp"
    );
    Ok(parent_canon.join(abs.file_name().context("missing output file name")?))
}

fn main() -> Result<()> {
    let usage = "Usage: native-history <ipc|stored|settings> --thread ID [--thread ID]... --output .tmp/FILE [--ipc PATH] [--executable PATH] [--home .tmp/DIR]";
    let mut args = env::args().skip(1);
    let mode = args.next().context(usage)?;
    if matches!(mode.as_str(), "-h" | "--help") {
        println!("{usage}");
        return Ok(());
    }
    ensure!(
        matches!(mode.as_str(), "ipc" | "stored" | "settings"),
        "{usage}"
    );
    let mut threads = Vec::new();
    let mut output: Option<PathBuf> = None;
    let mut ipc_path: Option<PathBuf> = None;
    let mut executable: Option<PathBuf> = None;
    let mut home: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--thread" => threads.push(args.next().context(usage)?),
            "--output" => output = Some(PathBuf::from(args.next().context(usage)?)),
            "--ipc" => ipc_path = Some(PathBuf::from(args.next().context(usage)?)),
            "--executable" => executable = Some(PathBuf::from(args.next().context(usage)?)),
            "--home" => home = Some(PathBuf::from(args.next().context(usage)?)),
            _ => bail!("{usage}"),
        }
    }
    ensure!(!threads.is_empty(), "{usage}");
    let root = repo_root();
    let out_path = ensure_tmp_output(&root, &output.context(usage)?)?;
    let mut result = json!({
        "mode": mode,
        "readOnly": true,
        "threads": [],
    });

    if matches!(mode.as_str(), "ipc" | "settings") {
        let mut client = LiveIpc::connect(&ipc_path.context("--ipc required")?)?;
        let run_res = (|| -> Result<()> {
            for thread_id in &threads {
                let owner = client.owner(thread_id)?;
                let mut record = Map::from_iter([
                    ("threadId".into(), json!(thread_id)),
                    (
                        "ownerHash".into(),
                        json!(hex::encode(Sha256::digest(owner.as_bytes()))),
                    ),
                ]);
                if mode == "settings" {
                    record.insert(
                        "settings".into(),
                        measure_settings_with(&mut client, thread_id, &owner)?,
                    );
                    record.insert(
                        "ownerUnchanged".into(),
                        json!(client.owner(thread_id)? == owner),
                    );
                    result["threads"]
                        .as_array_mut()
                        .unwrap()
                        .push(Value::Object(record));
                    continue;
                }
                record.insert(
                    "snapshot".into(),
                    client.measure(thread_id, &owner, Duration::from_secs(30))?,
                );
                let mut pages = Vec::new();
                for method in PAGE_METHODS {
                    let mut params = Map::from_iter([
                        ("threadId".into(), json!(thread_id)),
                        ("limit".into(), json!(2)),
                        ("sortDirection".into(), json!("desc")),
                    ]);
                    if method == "thread/turns/list" {
                        params.insert("itemsView".into(), json!("notLoaded"));
                    }
                    let start = Instant::now();
                    let entry = match client.request(
                        method,
                        Value::Object(params),
                        Some(&owner),
                        Duration::from_secs(3),
                    ) {
                        Ok(reply) => {
                            let mut keys: Vec<String> = reply
                                .get("result")
                                .and_then(Value::as_object)
                                .map(|m| m.keys().cloned().collect())
                                .unwrap_or_default();
                            keys.sort();
                            json!({
                                "method": method,
                                "accepted": true,
                                "resultKeys": keys,
                                "seconds": start.elapsed().as_secs_f64(),
                            })
                        }
                        Err(err) => {
                            let mut msg = err.to_string();
                            msg.truncate(250);
                            json!({
                                "method": method,
                                "accepted": false,
                                "error": msg,
                                "seconds": start.elapsed().as_secs_f64(),
                            })
                        }
                    };
                    pages.push(entry);
                }
                record.insert("pages".into(), Value::Array(pages));
                record.insert(
                    "ownerUnchanged".into(),
                    json!(client.owner(thread_id)? == owner),
                );
                result["threads"]
                    .as_array_mut()
                    .unwrap()
                    .push(Value::Object(record));
            }
            Ok(())
        })();
        result["sentMethods"] = json!(client.sent);
        fs::write(&out_path, serde_json::to_string_pretty(&result)?)?;
        run_res?;
    } else {
        let mut client = StoredReader::launch(
            &root,
            &executable.context("--executable required")?,
            &home.context("--home required")?,
        )?;
        result["isolatedProcessStartSeconds"] = json!(client.start_seconds);
        let run_res = (|| -> Result<()> {
            let before = client.request("thread/loaded/list", json!({}))?;
            for thread_id in &threads {
                let mut attempts = Vec::new();
                for _ in 0..2 {
                    let start_idx = client.metrics.len();
                    let mut entry = match stored_pages(&mut client, thread_id) {
                        Ok(val) => val,
                        Err(err) => {
                            let mut msg = err.to_string();
                            msg.truncate(300);
                            json!({"error": msg})
                        }
                    };
                    let failed = entry.get("error").is_some();
                    entry["metrics"] = json!(&client.metrics[start_idx..]);
                    attempts.push(entry);
                    if failed {
                        break;
                    }
                }
                result["threads"].as_array_mut().unwrap().push(json!({
                    "threadId": thread_id,
                    "attempts": attempts,
                }));
            }
            let after = client.request("thread/loaded/list", json!({}))?;
            let before_arr = before.get("data").and_then(Value::as_array);
            let after_arr = after.get("data").and_then(Value::as_array);
            result["loadedBeforeCount"] = json!(before_arr.map_or(0, Vec::len));
            result["loadedAfterCount"] = json!(after_arr.map_or(0, Vec::len));
            result["noThreadLoaded"] = json!(
                before_arr.is_some_and(Vec::is_empty) && after_arr.is_some_and(Vec::is_empty)
            );
            Ok(())
        })();
        client.close();
        fs::write(&out_path, serde_json::to_string_pretty(&result)?)?;
        run_res?;
    }

    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockIpc {
        calls: Vec<(String, Value, Option<String>)>,
    }

    impl IpcTransport for MockIpc {
        fn request(
            &mut self,
            method: &str,
            params: Value,
            target: Option<&str>,
            _timeout: Duration,
        ) -> Result<Value> {
            self.calls
                .push((method.to_owned(), params, target.map(str::to_owned)));
            Ok(json!({"result": {"settings": {"model": "fixture"}}}))
        }

        fn follow(&mut self, _thread_id: &str, _owner: &str, _enabled: bool) -> Result<()> {
            panic!("metadata must not subscribe");
        }
    }

    #[test]
    fn settings_probe_never_subscribes_or_exposes_settings_values() -> Result<()> {
        let mut ipc = MockIpc { calls: Vec::new() };
        let value = measure_settings_with(&mut ipc, "thread", "original-owner")?;
        assert_eq!(ipc.calls.len(), 1);
        assert_eq!(ipc.calls[0].0, "thread-follower-read-model-settings");
        assert_eq!(ipc.calls[0].1, json!({"conversationId": "thread"}));
        assert_eq!(ipc.calls[0].2.as_deref(), Some("original-owner"));
        assert_eq!(value["resultKeys"], json!(["settings"]));
        assert!(!value.to_string().contains("fixture"));
        Ok(())
    }

    #[test]
    fn write_resume_and_full_read_rejected() {
        for method in [
            "thread/resume",
            "turn/start",
            "thread/start",
            "thread/fork",
            "thread/goal/set",
            "thread-follower-load-complete-history",
        ] {
            assert!(read_params(method, &json!({"threadId": "a"})).is_err());
            assert!(
                validate_ipc_outbound(&json!({"method": method, "params": {"threadId": "a"}}))
                    .is_err()
            );
        }
        for include in [Value::Null, Value::Bool(true)] {
            assert!(
                read_params(
                    "thread/read",
                    &json!({"threadId": "a", "includeTurns": include})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn unbounded_body_reads_rejected() {
        for params in [
            json!({"threadId": "a", "sortDirection": "desc"}),
            json!({"threadId": "a", "sortDirection": "desc", "limit": 0}),
            json!({"threadId": "a", "sortDirection": "desc", "limit": 101}),
            json!({"threadId": "a", "sortDirection": "desc", "limit": true}),
            json!({"threadId": "a", "sortDirection": "desc", "limit": 20, "itemsView": "full"}),
        ] {
            assert!(read_params("thread/turns/list", &params).is_err());
        }
    }

    #[test]
    fn real_snapshot_shape_and_thread_isolation() {
        let mut obs = SnapshotObserver::new();
        obs.target = Some("a".into());
        obs.last_frame = Some(FrameTiming {
            bytes: 1000,
            transfer_seconds: 0.01,
            received_at: Instant::now(),
        });
        let mut message = json!({
            "method": "thread-stream-state-changed",
            "sourceClientId": "owner",
            "params": {
                "conversationId": "a",
                "change": {
                    "type": "snapshot",
                    "revision": 9,
                    "conversationState": {"id": "b", "turns": []}
                }
            }
        });
        obs.event(&message);
        assert!(obs.result.is_none());

        message["params"]["change"]["conversationState"] = json!({"id": "a", "turns": [{}, {}]});
        obs.event(&message);
        let res = obs.result.unwrap();
        assert_eq!(res["bytes"], 1000);
        assert_eq!(res["turns"], 2);
    }

    struct FakeReader<F>(F);
    impl<F: FnMut(&str, Value) -> Result<Value>> PageReader for FakeReader<F> {
        fn request(&mut self, method: &str, params: Value) -> Result<Value> {
            (self.0)(method, params)
        }
    }

    #[test]
    fn two_pages_no_full_hydration_or_repeat_and_no_fallback() -> Result<()> {
        let mut calls = Vec::new();
        let mut reader = FakeReader(|method: &str, params: Value| {
            read_params(method, &params)?;
            calls.push((method.to_owned(), params.clone()));
            match method {
                "thread/read" => Ok(json!({"thread": {"id": "a"}})),
                "thread/turns/list" => Ok(json!({"data": [{"id": "turn", "items": []}]})),
                _ => {
                    let i = if params.get("cursor").is_some() { 2 } else { 1 };
                    Ok(json!({
                        "data": [{"turnId": "turn", "item": {"id": i.to_string()}}],
                        "nextCursor": if i == 1 { json!("older") } else { Value::Null }
                    }))
                }
            }
        });
        let res = stored_pages(&mut reader, "a")?;
        assert_eq!(res["pages"].as_array().unwrap().len(), 2);
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[3].1["cursor"], "older");

        let mut fail_calls = Vec::new();
        let mut failing = FakeReader(|method: &str, _params: Value| {
            fail_calls.push(method.to_owned());
            if method == "thread/read" {
                return Ok(json!({"thread": {"id": "a"}}));
            }
            bail!("unsupported")
        });
        assert!(stored_pages(&mut failing, "a").is_err());
        assert_eq!(fail_calls, vec!["thread/read", "thread/turns/list"]);
        Ok(())
    }

    #[test]
    fn runtime_requires_isolated_home() {
        let root = repo_root();
        let outside = env::temp_dir().join("non-isolated-codex-home");
        assert!(verify_isolated_home(&root, &outside).is_err());
    }
}
