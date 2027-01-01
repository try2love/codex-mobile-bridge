use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct RawRequest {
    pub method: String,
    pub target: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub request_bytes: usize,
}

impl RawRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn query_first(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

pub fn read_http_request(stream: &mut TcpStream) -> Option<RawRequest> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut request_line = Vec::new();
    match reader.read_until(b'\n', &mut request_line) {
        Ok(0) | Err(_) => return None,
        Ok(_) => {}
    }
    let mut header_bytes = request_line.len();
    let line = String::from_utf8_lossy(&request_line)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut raw = Vec::new();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => return None,
            Ok(count) => header_bytes += count,
        }
        let trimmed = String::from_utf8_lossy(&raw)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let content_length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("Content-Length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return None;
    }
    let (path, query) = split_target(&target);
    Some(RawRequest {
        method,
        target,
        path,
        query,
        headers,
        body,
        request_bytes: header_bytes,
    })
}

pub fn split_target(target: &str) -> (String, Vec<(String, String)>) {
    let without_fragment = target.split('#').next().unwrap_or(target);
    let (path, raw_query) = match without_fragment.split_once('?') {
        Some((path, query)) => (path, query),
        None => (without_fragment, ""),
    };
    let mut pairs = Vec::new();
    for item in raw_query.split('&').filter(|part| !part.is_empty()) {
        let (key, value) = item.split_once('=').unwrap_or((item, ""));
        pairs.push((percent_decode_query(key), percent_decode_query(value)));
    }
    (path.to_string(), pairs)
}

fn percent_decode_query(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        206 => "Partial Content",
        302 => "Found",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        416 => "Requested Range Not Satisfiable",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Response",
    }
}

pub fn write_response_head(
    stream: &mut TcpStream,
    version: &str,
    status: u16,
    headers: &[(&str, String)],
) -> std::io::Result<()> {
    write!(stream, "{version} {status} {}\r\n", status_reason(status))?;
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n")?;
    }
    write!(stream, "\r\n")?;
    stream.flush()
}

pub fn write_full_response(
    stream: &mut TcpStream,
    version: &str,
    status: u16,
    headers: &[(&str, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut all = Vec::with_capacity(headers.len() + 2);
    let has_len = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Content-Length"));
    let has_conn = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Connection"));
    all.extend_from_slice(headers);
    if !has_len {
        all.push(("Content-Length", body.len().to_string()));
    }
    if !has_conn {
        all.push(("Connection", "close".to_string()));
    }
    write_response_head(stream, version, status, &all)?;
    stream.write_all(body)?;
    stream.flush()
}

pub struct LoopbackServer {
    port: u16,
    stop: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    on_stop: Option<Box<dyn Fn() + Send + Sync>>,
}

impl LoopbackServer {
    pub fn start<F>(handler: F) -> Result<Self>
    where
        F: Fn(TcpStream, u16, Arc<AtomicBool>) + Send + Sync + 'static,
    {
        Self::start_with_stop(handler, || {})
    }

    pub fn start_with_stop<F, S>(handler: F, on_stop: S) -> Result<Self>
    where
        F: Fn(TcpStream, u16, Arc<AtomicBool>) + Send + Sync + 'static,
        S: Fn() + Send + Sync + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).context("bind loopback fixture")?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let accept_thread = thread::spawn(move || {
            let mut workers = Vec::new();
            while let Ok((stream, _)) = listener.accept() {
                if stop_flag.load(Ordering::SeqCst) {
                    let _ = stream.shutdown(Shutdown::Both);
                    break;
                }
                let handler = Arc::clone(&handler);
                let worker_stop = Arc::clone(&stop_flag);
                workers.push(thread::spawn(move || {
                    handler(stream, port, worker_stop);
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });
        Ok(Self {
            port,
            stop,
            accept_thread: Some(accept_thread),
            on_stop: Some(Box::new(on_stop)),
        })
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    #[cfg(test)]
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn shutdown(&mut self) {
        if !self.stop.swap(true, Ordering::SeqCst) {
            if let Some(callback) = &self.on_stop {
                callback();
            }
            let _ = TcpStream::connect(("127.0.0.1", self.port));
        }
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub const BINDING_COOKIE_NAME: &str = "codex_mobile_session_0123456789abcdef01234567";
pub const IOS_USER_AGENT: &str = "BridgeMobile/2.2.3-preview.4-iOS";

#[derive(Default)]
pub struct BindingRecoveryState {
    mode: Mutex<String>,
    failures: Mutex<Vec<String>>,
}

impl BindingRecoveryState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            mode: Mutex::new("valid".to_string()),
            failures: Mutex::new(Vec::new()),
        })
    }

    pub fn check(&self) -> Result<()> {
        let failures = self.failures.lock().unwrap();
        if !failures.is_empty() {
            bail!("{}", failures.join("; "));
        }
        Ok(())
    }
}

pub fn start_binding_recovery_server() -> Result<(LoopbackServer, Arc<BindingRecoveryState>)> {
    let state = BindingRecoveryState::new();
    let handler_state = Arc::clone(&state);
    let server = LoopbackServer::start(move |mut stream, _port, _stop| {
        let Some(req) = read_http_request(&mut stream) else {
            return;
        };
        if req.target.starts_with("/control/") {
            if let Some(next) = req.target.rsplit('/').next() {
                *handler_state.mode.lock().unwrap() = next.to_string();
            }
            let _ = write_full_response(&mut stream, "HTTP/1.0", 200, &[], &[]);
            return;
        }
        let mode = handler_state.mode.lock().unwrap().clone();
        if mode == "redirect" {
            let _ = write_full_response(
                &mut stream,
                "HTTP/1.0",
                302,
                &[("Location", "/capture".to_string())],
                &[],
            );
            return;
        }
        if req.target == "/capture" {
            handler_state
                .failures
                .lock()
                .unwrap()
                .push("Recovery followed a redirect".to_string());
            let _ = write_full_response(&mut stream, "HTTP/1.0", 500, &[], &[]);
            return;
        }
        if req.header("User-Agent") != Some(IOS_USER_AGENT) {
            handler_state.failures.lock().unwrap().push(format!(
                "unexpected User-Agent {:?}",
                req.header("User-Agent")
            ));
            let _ = write_full_response(&mut stream, "HTTP/1.0", 500, &[], &[]);
            return;
        }
        let relay = req.target.starts_with("/d/fixture/");
        let legacy = mode == "legacy";
        let selected = if relay || legacy {
            "codex_mobile_session"
        } else {
            BINDING_COOKIE_NAME
        };
        let expected_cookie = format!("{selected}=valid-device-binding");
        let mut valid = req.header("Cookie") == Some(expected_cookie.as_str());
        if mode == "revoked" {
            valid = false;
        }
        let name = if mode == "wrong-name" {
            "codex_mobile_session_ffffffffffffffffffffffff"
        } else {
            selected
        };
        let mut body = if !relay && !legacy {
            serde_json::to_vec(&json!({ "authenticated": valid, "cookieName": name })).unwrap()
        } else {
            serde_json::to_vec(&json!({
                "authenticated": valid,
                "relay": relay,
                "trustedDevice": true,
            }))
            .unwrap()
        };
        if mode == "oversize" {
            body.extend(std::iter::repeat_n(b' ', 65_537));
        }
        let _ = write_full_response(&mut stream, "HTTP/1.0", 200, &[], &body);
    })?;
    Ok((server, state))
}

#[derive(Clone, Debug)]
pub struct CloudRequestRecord {
    pub path: String,
    pub cookie: Option<String>,
    pub grant: Option<String>,
    pub origin: Option<String>,
}

pub struct CloudFixtureState {
    pub authority: String,
    pub payload: Vec<u8>,
    pub requests: Mutex<Vec<CloudRequestRecord>>,
}

impl CloudFixtureState {
    pub fn new() -> Arc<Self> {
        let mut payload = Vec::with_capacity(251 * 9000);
        let cycle: Vec<u8> = (0u8..251).collect();
        for _ in 0..9000 {
            payload.extend_from_slice(&cycle);
        }
        Arc::new(Self {
            authority: "a".repeat(32),
            payload,
            requests: Mutex::new(Vec::new()),
        })
    }

    pub fn verify(&self, base_url: &str) -> Result<()> {
        let requests = self.requests.lock().unwrap();
        if requests.is_empty() {
            bail!("cloud fixture received no requests");
        }
        for item in requests.iter() {
            if item.cookie.is_some()
                || item.grant.as_deref() != Some(self.authority.as_str())
                || item.origin.as_deref() != Some(base_url)
            {
                bail!("unexpected cloud request credentials: {item:?}");
            }
            if item.path == "/capture" {
                bail!("cloud request followed redirect to /capture");
            }
        }
        let downloads: Vec<_> = requests
            .iter()
            .filter(|item| item.path.starts_with("/api/sessions/"))
            .collect();
        if downloads.len() != 3 {
            bail!(
                "expected 3 cloud session range requests, got {}",
                downloads.len()
            );
        }
        let inbox: Vec<_> = requests
            .iter()
            .map(|request| request.path.as_str())
            .filter(|path| path.starts_with("/api/mobile/events"))
            .collect();
        if inbox
            != [
                "/api/mobile/events?after=42&appUpdates=1",
                "/api/mobile/events?after=43",
            ]
        {
            bail!("unexpected cloud inbox requests: {inbox:?}");
        }
        Ok(())
    }
}

pub fn start_cloud_server() -> Result<(LoopbackServer, Arc<CloudFixtureState>)> {
    let state = CloudFixtureState::new();
    let handler_state = Arc::clone(&state);
    let server = LoopbackServer::start(move |mut stream, _port, _stop| {
        let Some(req) = read_http_request(&mut stream) else {
            return;
        };
        handler_state
            .requests
            .lock()
            .unwrap()
            .push(CloudRequestRecord {
                path: req.target.clone(),
                cookie: req.header("Cookie").map(str::to_string),
                grant: req.header("X-CMB-Cloud-View").map(str::to_string),
                origin: req.header("Origin").map(str::to_string),
            });
        if req.header("X-CMB-Cloud-View") != Some(handler_state.authority.as_str()) {
            let _ = write_full_response(&mut stream, "HTTP/1.0", 403, &[], &[]);
            return;
        }
        if req.target == "/api/redirect" {
            let _ = write_full_response(
                &mut stream,
                "HTTP/1.0",
                302,
                &[("Location", "/capture".to_string())],
                &[],
            );
            return;
        }
        if req.target == "/api/late" {
            thread::sleep(Duration::from_millis(350));
        }
        if req.target.starts_with("/api/sessions/") {
            let Some((start, requested_end)) = req.header("Range").and_then(parse_byte_range)
            else {
                let _ = write_full_response(&mut stream, "HTTP/1.0", 416, &[], &[]);
                return;
            };
            let end = requested_end.min(handler_state.payload.len().saturating_sub(1));
            let body = &handler_state.payload[start..=end];
            let _ = write_full_response(
                &mut stream,
                "HTTP/1.0",
                206,
                &[
                    (
                        "Content-Range",
                        format!("bytes {start}-{end}/{}", handler_state.payload.len()),
                    ),
                    ("ETag", "\"cloud-fixture\"".to_string()),
                    ("Content-Type", "application/json".to_string()),
                ],
                body,
            );
        } else {
            let body =
                serde_json::to_vec(&json!({ "authenticated": true, "fixture": true })).unwrap();
            let _ = write_full_response(
                &mut stream,
                "HTTP/1.0",
                200,
                &[("Content-Type", "application/json".to_string())],
                &body,
            );
        }
    })?;
    Ok((server, state))
}

#[derive(Clone, Debug)]
pub struct DownloadRequestRecord {
    pub scenario: String,
    pub start: usize,
    pub if_range: Option<String>,
    pub cookie: Option<String>,
    pub agent: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TransferTiming {
    pub scenario: String,
    pub cloud: bool,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub offset: usize,
    pub bytes: usize,
    pub generation_seconds: f64,
    pub write_seconds: f64,
    pub sleep_seconds: f64,
}

pub struct DownloadFixtureState {
    content: Vec<u8>,
    chunk_pattern: Vec<u8>,
    requests: Mutex<Vec<DownloadRequestRecord>>,
    cloud_requests: Mutex<Vec<DownloadRequestRecord>>,
    redirected: AtomicBool,
    transfer_timings: Mutex<Vec<TransferTiming>>,
}

impl DownloadFixtureState {
    pub fn new() -> Arc<Self> {
        let content_len = 3 * 1024 * 1024 + 301;
        let cycle: Vec<u8> = (0u8..251).collect();
        let mut content = Vec::with_capacity(content_len + 251);
        while content.len() < content_len {
            content.extend_from_slice(&cycle);
        }
        content.truncate(content_len);
        let mut chunk_pattern = Vec::with_capacity(16_384 + 502);
        while chunk_pattern.len() < 16_384 + 251 {
            chunk_pattern.extend_from_slice(&cycle);
        }
        Arc::new(Self {
            content,
            chunk_pattern,
            requests: Mutex::new(Vec::new()),
            cloud_requests: Mutex::new(Vec::new()),
            redirected: AtomicBool::new(false),
            transfer_timings: Mutex::new(Vec::new()),
        })
    }

    pub fn verify(&self) -> Result<()> {
        if self.redirected.load(Ordering::SeqCst) {
            bail!("Downloader leaked a request to the redirect target");
        }
        let requests = self.requests.lock().unwrap();
        if !requests
            .iter()
            .all(|row| row.agent.as_deref() == Some(IOS_USER_AGENT))
        {
            bail!("direct download request missing expected iOS User-Agent");
        }
        let resumed: Vec<_> = requests
            .iter()
            .filter(|row| row.scenario == "pause" && row.start > 0)
            .collect();
        if resumed.is_empty()
            || !resumed.iter().all(|row| {
                row.if_range.as_deref() == Some("\"fixture\"")
                    && row.cookie.as_deref() == Some("codex_mobile_session=renewed")
            })
        {
            bail!("direct paused download did not resume with If-Range and renewed cookie");
        }
        if requests
            .iter()
            .filter(|row| row.scenario == "revoked")
            .count()
            != 1
        {
            bail!("Resume sent a request without current credentials");
        }
        if requests
            .iter()
            .any(|row| row.scenario == "cancel-before-auth")
        {
            bail!("Delayed credentials started a cancelled task");
        }
        let cloud_requests = self.cloud_requests.lock().unwrap();
        if !cloud_requests
            .iter()
            .all(|row| row.agent.as_deref() == Some(IOS_USER_AGENT))
        {
            bail!("cloud download request missing expected iOS User-Agent");
        }
        let cloud_resumed: Vec<_> = cloud_requests
            .iter()
            .filter(|row| row.scenario == "pause" && row.start > 0)
            .collect();
        if cloud_resumed.is_empty()
            || !cloud_resumed.iter().all(|row| {
                row.if_range.as_deref() == Some("\"fixture\"")
                    && row.cookie.as_deref() == Some("bridge_dev_web_client=renewed")
            })
        {
            bail!("cloud paused download did not resume with If-Range and renewed cookie");
        }
        if cloud_requests
            .iter()
            .filter(|row| row.scenario == "revoked")
            .count()
            != 1
        {
            bail!("cloud revoked download count mismatch");
        }
        if cloud_requests
            .iter()
            .any(|row| row.scenario == "cancel-before-auth")
        {
            bail!("cloud cancelled task sent a request after delayed credentials");
        }
        Ok(())
    }

    pub fn print_timings(&self) {
        let rows = self.transfer_timings.lock().unwrap();
        let keys: BTreeSet<(String, bool)> = rows
            .iter()
            .map(|row| (row.scenario.clone(), row.cloud))
            .collect();
        for (scenario, cloud) in keys {
            let matching: Vec<_> = rows
                .iter()
                .filter(|row| row.scenario == scenario && row.cloud == cloud)
                .collect();
            if matching.is_empty() {
                continue;
            }
            let last = matching.last().unwrap();
            let elapsed = last
                .finished
                .unwrap_or_else(Instant::now)
                .duration_since(matching[0].started)
                .as_secs_f64();
            let summary = json!({
                "scenario": scenario,
                "cloud": cloud,
                "requests": matching.len(),
                "lastOffset": last.offset,
                "bytes": matching.iter().map(|row| row.bytes).sum::<usize>(),
                "generationSeconds": round3(matching.iter().map(|row| row.generation_seconds).sum()),
                "writeSeconds": round3(matching.iter().map(|row| row.write_seconds).sum()),
                "sleepSeconds": round3(matching.iter().map(|row| row.sleep_seconds).sum()),
                "elapsedSeconds": round3(elapsed),
            });
            println!("Download fixture timing: {summary}");
        }
    }
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

pub fn start_download_server() -> Result<(LoopbackServer, Arc<DownloadFixtureState>)> {
    let state = DownloadFixtureState::new();
    let handler_state = Arc::clone(&state);
    let server = LoopbackServer::start(move |mut stream, port, stop| {
        while !stop.load(Ordering::SeqCst) {
            let Some(req) = read_http_request(&mut stream) else {
                break;
            };
            let close = handle_download_request(&mut stream, port, &req, &handler_state);
            if close
                || req
                    .header("Connection")
                    .is_some_and(|v| v.eq_ignore_ascii_case("close"))
            {
                break;
            }
        }
    })?;
    Ok((server, state))
}

fn handle_download_request(
    stream: &mut TcpStream,
    port: u16,
    req: &RawRequest,
    state: &DownloadFixtureState,
) -> bool {
    if req.target == "/capture" {
        state.redirected.store(true, Ordering::SeqCst);
        let _ = write_full_response(
            stream,
            "HTTP/1.1",
            200,
            &[("Connection", "keep-alive".into())],
            &[],
        );
        return false;
    }
    if req.path == "/api/sessions/diagnostics" {
        let slow = req.query_first("thread") == Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        let body = if slow {
            vec![b'x'; 2 * 1024 * 1024]
        } else {
            b"{\"hosts\":[],\"phase\":\"discovery\"}".to_vec()
        };
        state.requests.lock().unwrap().push(DownloadRequestRecord {
            scenario: "diagnostic".to_string(),
            start: 0,
            if_range: req.header("If-Range").map(str::to_string),
            cookie: req.header("Cookie").map(str::to_string),
            agent: req.header("User-Agent").map(str::to_string),
        });
        if req.header("Cookie") != Some("codex_mobile_session=fixture") {
            let _ = write_full_response(stream, "HTTP/1.1", 401, &[], &[]);
            return true;
        }
        let mut headers = vec![
            ("Content-Length", body.len().to_string()),
            (
                "Content-Disposition",
                "attachment; filename=\"codex-session-diagnostics.json\"".to_string(),
            ),
        ];
        if slow {
            headers.push(("ETag", "\"changing-report\"".to_string()));
        }
        if write_response_head(stream, "HTTP/1.1", 200, &headers).is_err() {
            return true;
        }
        if slow {
            for chunk in body.chunks(16_384) {
                if stream.write_all(chunk).is_err() || stream.flush().is_err() {
                    return true;
                }
                thread::sleep(Duration::from_millis(14));
            }
        } else if stream.write_all(&body).is_err() || stream.flush().is_err() {
            return true;
        }
        return false;
    }
    let Some(scenario) = req.query_first("case") else {
        let _ = write_full_response(stream, "HTTP/1.1", 400, &[], &[]);
        return true;
    };
    let Some((start, requested_end)) = req.header("Range").and_then(parse_strict_byte_range) else {
        let _ = write_full_response(stream, "HTTP/1.1", 416, &[], &[]);
        return true;
    };
    let cloud = req.path.starts_with("/d/");
    let record = DownloadRequestRecord {
        scenario: scenario.to_string(),
        start,
        if_range: req.header("If-Range").map(str::to_string),
        cookie: req.header("Cookie").map(str::to_string),
        agent: req.header("User-Agent").map(str::to_string),
    };
    if cloud {
        state.cloud_requests.lock().unwrap().push(record);
    } else {
        state.requests.lock().unwrap().push(record);
    }
    if cloud {
        let expected_path = "/d/01234567-89ab-cdef-0123-456789abcdef/api/desktop-sessions/claude/workspace/download";
        let expected_cookie = format!(
            "bridge_dev_web_client={}",
            if start > 0 { "renewed" } else { "fixture" }
        );
        let expected_origin = format!("http://127.0.0.1:{port}");
        if req.path != expected_path
            || req.header("Cookie") != Some(expected_cookie.as_str())
            || req.header("Origin") != Some(expected_origin.as_str())
        {
            println!(
                "Cloud fixture rejected request: {}",
                json!({
                    "pathMatches": req.path == expected_path,
                    "cookieMatches": req.header("Cookie") == Some(expected_cookie.as_str()),
                    "originMatches": req.header("Origin") == Some(expected_origin.as_str()),
                })
            );
            let _ = write_full_response(stream, "HTTP/1.1", 403, &[], &[]);
            return true;
        }
    }
    if scenario == "unauthorized" {
        let _ = write_full_response(stream, "HTTP/1.1", 401, &[], &[]);
        return true;
    }
    if matches!(scenario, "changed-409" | "offline-409") && start > 0 {
        let code = if scenario == "changed-409" {
            "download_changed"
        } else {
            "desktop_unavailable"
        };
        let body = serde_json::to_vec(&json!({ "code": code })).unwrap();
        let _ = write_full_response(stream, "HTTP/1.1", 409, &[], &body);
        return true;
    }
    if scenario == "redirect" {
        let _ = write_full_response(
            stream,
            "HTTP/1.1",
            302,
            &[("Location", "/capture".to_string())],
            &[],
        );
        return true;
    }
    if scenario == "empty" || (scenario == "unknown-range" && start == state.content.len()) {
        let _ = write_full_response(
            stream,
            "HTTP/1.1",
            416,
            &[
                ("Content-Range", format!("bytes */{start}")),
                ("ETag", "\"fixture\"".to_string()),
            ],
            &[],
        );
        return true;
    }
    if scenario == "unknown" {
        let _ = write_response_head(
            stream,
            "HTTP/1.1",
            200,
            &[("Connection", "close".to_string())],
        );
        let _ = stream.write_all(&state.content[..30_000]);
        let _ = stream.flush();
        return true;
    }
    let payload_size = if scenario == "large" {
        55 * 1024 * 1024
    } else {
        state.content.len()
    };
    let started = Instant::now();
    let end = requested_end.min(payload_size - 1);
    let changed = matches!(scenario, "changed" | "etag") && start > 0;
    let status = if matches!(scenario, "changed" | "ignored-range") && start > 0 {
        200
    } else {
        206
    };
    let mut headers = Vec::new();
    if scenario != "no-etag" {
        headers.push((
            "ETag",
            if changed { "\"new\"" } else { "\"fixture\"" }.to_string(),
        ));
    }
    let total = if scenario == "oversize" {
        9_007_199_254_740_992u64.to_string()
    } else if scenario == "unknown-range" {
        "*".to_string()
    } else {
        payload_size.to_string()
    };
    let range_start = start + usize::from(scenario == "wrong-range");
    headers.push((
        "Content-Range",
        format!("bytes {range_start}-{end}/{total}"),
    ));
    headers.push(("Content-Length", (end - start + 1).to_string()));
    headers.push((
        "Content-Disposition",
        "attachment; filename=\"fixture.bin\"".to_string(),
    ));
    if write_response_head(stream, "HTTP/1.1", status, &headers).is_err() {
        return true;
    }
    let mut timing = TransferTiming {
        scenario: scenario.to_string(),
        cloud,
        started,
        finished: None,
        offset: start,
        bytes: 0,
        generation_seconds: 0.0,
        write_seconds: 0.0,
        sleep_seconds: 0.0,
    };
    let mut next_chunk = Instant::now();
    let mut offset = start;
    let mut aborted = false;
    while offset <= end {
        let generated_at = Instant::now();
        let count = 16_384.min(end + 1 - offset);
        let chunk = if scenario == "large" {
            let phase = offset % 251;
            &state.chunk_pattern[phase..phase + count]
        } else {
            &state.content[offset..offset + count]
        };
        let written_at = Instant::now();
        if stream.write_all(chunk).is_err() || stream.flush().is_err() {
            aborted = true;
            break;
        }
        let finished_at = Instant::now();
        timing.bytes += chunk.len();
        timing.generation_seconds += written_at.duration_since(generated_at).as_secs_f64();
        timing.write_seconds += finished_at.duration_since(written_at).as_secs_f64();
        timing.finished = Some(finished_at);
        if scenario != "large" {
            next_chunk += Duration::from_millis(14);
            let sleeping_at = Instant::now();
            if next_chunk > sleeping_at {
                thread::sleep(next_chunk - sleeping_at);
            }
            timing.sleep_seconds += Instant::now().duration_since(sleeping_at).as_secs_f64();
        }
        offset += count;
    }
    state.transfer_timings.lock().unwrap().push(timing);
    aborted
}

pub struct EventServerState {
    inner: Mutex<EventStateInner>,
    changed: Condvar,
    release: Condvar,
}

struct EventStateInner {
    cursor: i64,
    unread: Option<i64>,
    status: u16,
    stream_status: u16,
    app_update: i64,
    age_ms: u64,
    seen: bool,
    long_poll: u8,
    push_device: Option<String>,
    stream: String,
    requests: Vec<Value>,
    hold: bool,
    released: bool,
    revision: u64,
    stopped: bool,
}

impl EventServerState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(EventStateInner {
                cursor: 200,
                unread: None,
                status: 200,
                stream_status: 200,
                app_update: 0,
                age_ms: 0,
                seen: false,
                long_poll: 0,
                push_device: None,
                stream: "fixture-stream".to_string(),
                requests: Vec::new(),
                hold: false,
                released: true,
                revision: 0,
                stopped: false,
            }),
            changed: Condvar::new(),
            release: Condvar::new(),
        })
    }

    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.stopped = true;
        inner.released = true;
        self.changed.notify_all();
        self.release.notify_all();
    }

    pub fn requests_snapshot(&self) -> Vec<Value> {
        self.inner.lock().unwrap().requests.clone()
    }

    pub fn verify(&self, base_url: &str) -> Result<()> {
        for row in self.inner.lock().unwrap().requests.iter() {
            let agent = row.get("agent").and_then(Value::as_str);
            let origin = row.get("origin").and_then(Value::as_str);
            if agent != Some(IOS_USER_AGENT) || origin != Some(base_url) {
                bail!("unexpected iOS event request metadata: {row}");
            }
        }
        Ok(())
    }
}

fn push_registration(req: &RawRequest, port: u16, state: &EventServerState) -> Option<bool> {
    let origin = format!("http://127.0.0.1:{port}");
    if req.header("X-CSRF-Token") != Some("fixture")
        || req.header("Cookie") != Some("codex_mobile_session=fixture")
        || req.header("Origin") != Some(origin.as_str())
    {
        return None;
    }
    let value: Value = serde_json::from_slice(&req.body).ok()?;
    let device = value["deviceId"].as_str().filter(|id| !id.is_empty())?;
    if value["kind"] != "apns" {
        return None;
    }
    let enabled = value.get("enabled").map_or(Some(true), Value::as_bool)?;
    let mut inner = state.inner.lock().unwrap();
    if enabled {
        if inner.push_device.is_some() || value["token"] != "ab".repeat(32) {
            return None;
        }
        inner.push_device = Some(device.to_owned());
    } else {
        if value.get("token").is_some() || inner.push_device.as_deref() != Some(device) {
            return None;
        }
        inner.push_device = None;
    }
    Some(enabled)
}

pub fn start_event_server() -> Result<(LoopbackServer, Arc<EventServerState>)> {
    let state = EventServerState::new();
    let handler_state = Arc::clone(&state);
    let stop_state = Arc::clone(&state);
    let server = LoopbackServer::start_with_stop(
        move |mut stream, port, _stop| {
            let Some(mut req) = read_http_request(&mut stream) else {
                return;
            };
            if req.method == "POST" {
                if req.target == "/api/mobile/push" {
                    if let Some(registered) = push_registration(&req, port, &handler_state) {
                        let body = json!({"registered": registered}).to_string();
                        let _ =
                            write_full_response(&mut stream, "HTTP/1.0", 200, &[], body.as_bytes());
                    } else {
                        let _ = write_full_response(&mut stream, "HTTP/1.0", 403, &[], &[]);
                    }
                    return;
                }
                if req.target != "/api/mobile/events/read" {
                    let _ = write_full_response(&mut stream, "HTTP/1.0", 404, &[], &[]);
                    return;
                }
                let Ok(value) = serde_json::from_slice::<Value>(&req.body) else {
                    let _ = write_full_response(&mut stream, "HTTP/1.0", 400, &[], &[]);
                    return;
                };
                let through = value.get("through").and_then(Value::as_i64).unwrap_or(0);
                {
                    let mut inner = handler_state.inner.lock().unwrap();
                    if value.get("streamId").and_then(Value::as_str) != Some(inner.stream.as_str())
                    {
                        let _ = write_full_response(&mut stream, "HTTP/1.0", 409, &[], &[]);
                        return;
                    }
                    inner.unread = Some(0);
                    inner.revision += 1;
                    handler_state.changed.notify_all();
                }
                req.target = format!("{}?after={through}", req.target);
                let (path, query) = split_target(&req.target);
                req.path = path;
                req.query = query;
            }
            handle_event_get(&mut stream, &req, &handler_state);
        },
        move || stop_state.stop(),
    )?;
    Ok((server, state))
}

fn handle_event_get(stream: &mut TcpStream, req: &RawRequest, state: &EventServerState) {
    if req.target.starts_with("/control") {
        let requests = {
            let mut inner = state.inner.lock().unwrap();
            let mut touched = false;
            for (key, value) in &req.query {
                match key.as_str() {
                    "cursor" => {
                        if let Ok(parsed) = value.parse() {
                            inner.cursor = parsed;
                            touched = true;
                        }
                    }
                    "status" => {
                        if let Ok(parsed) = value.parse() {
                            inner.status = parsed;
                            touched = true;
                        }
                    }
                    "unread" => {
                        if let Ok(parsed) = value.parse() {
                            inner.unread = Some(parsed);
                            touched = true;
                        }
                    }
                    "streamStatus" => {
                        if let Ok(parsed) = value.parse() {
                            inner.stream_status = parsed;
                        }
                    }
                    "age" => inner.age_ms = value.parse().unwrap_or_default(),
                    "seen" => inner.seen = value != "0",
                    "longPoll" => inner.long_poll = value.parse().unwrap_or_default(),
                    "appUpdate" => {
                        if let Ok(parsed) = value.parse() {
                            inner.app_update = parsed;
                            touched = true;
                        }
                    }
                    "stream" => {
                        inner.stream = value.clone();
                        touched = true;
                    }
                    "hold" => {
                        inner.hold = true;
                        inner.released = false;
                    }
                    "release" => {
                        inner.released = true;
                        state.release.notify_all();
                    }
                    "change" => touched = true,
                    _ => {}
                }
            }
            if touched {
                inner.revision += 1;
                state.changed.notify_all();
            }
            inner.requests.clone()
        };
        let body = serde_json::to_vec(&json!({ "requests": requests })).unwrap();
        let _ = write_full_response(stream, "HTTP/1.0", 200, &[], &body);
        return;
    }
    let row = json!({
        "target": req.target,
        "requestBytes": req.request_bytes,
        "cloudGrant": req.header("X-CMB-Cloud-View"),
        "cookie": req.header("Cookie"),
        "origin": req.header("Origin"),
        "agent": req.header("User-Agent"),
    });
    if req.target == "/api/auth" {
        state.inner.lock().unwrap().requests.push(row);
        let body = serde_json::to_vec(&json!({
            "authenticated": true,
            "trustedDevice": true,
            "cookieName": "codex_mobile_session",
            "csrf": "fixture",
        }))
        .unwrap();
        let _ = write_full_response(
            stream,
            "HTTP/1.0",
            200,
            &[("Content-Type", "application/json".to_string())],
            &body,
        );
        return;
    }
    if req.target == "/api/updates" {
        let stream_status = {
            let mut inner = state.inner.lock().unwrap();
            inner.requests.push(row);
            inner.stream_status
        };
        if stream_status != 200 {
            let _ = write_full_response(stream, "HTTP/1.0", stream_status, &[], &[]);
            return;
        }
        if write_response_head(
            stream,
            "HTTP/1.0",
            200,
            &[
                ("Content-Type", "text/event-stream".to_string()),
                ("Connection", "close".to_string()),
            ],
        )
        .is_err()
        {
            return;
        }
        let mut revision: Option<u64> = None;
        loop {
            let (stopped, current) = {
                let guard = state.inner.lock().unwrap();
                let (guard, _) = state
                    .changed
                    .wait_timeout_while(guard, Duration::from_millis(200), |inner| {
                        !inner.stopped && Some(inner.revision) == revision
                    })
                    .unwrap();
                (guard.stopped, guard.revision)
            };
            if stopped {
                break;
            }
            let frame: &[u8] = if Some(current) != revision {
                b"data: changed\n\n"
            } else {
                b": heartbeat\n\n"
            };
            if stream.write_all(frame).is_err() || stream.flush().is_err() {
                break;
            }
            revision = Some(current);
        }
        return;
    }

    let request_index = {
        let mut inner = state.inner.lock().unwrap();
        let index = inner.requests.len();
        inner.requests.push(row);
        if inner.hold {
            inner.hold = false;
            let _ = state
                .release
                .wait_timeout_while(inner, Duration::from_secs(5), |s| !s.released && !s.stopped);
        }
        index
    };
    let after = req
        .query_first("after")
        .and_then(|raw| raw.parse::<i64>().ok())
        .unwrap_or(0);
    let (status, body) = {
        let inner = state.inner.lock().unwrap();
        let revision = inner.revision;
        let inner = if inner.long_poll == 2
            && req.query_first("wait").is_some()
            && req.query_first("revision") == Some(format!("{revision:032x}").as_str())
            && after == inner.cursor
        {
            state
                .changed
                .wait_timeout_while(inner, Duration::from_secs(4), |current| {
                    current.revision == revision && !current.stopped
                })
                .unwrap()
                .0
        } else {
            inner
        };
        let cursor = inner.cursor;
        let first_seq = 1.max(cursor - 199);
        let repeated_body = "消息内容".repeat(30);
        let mut events = Vec::new();
        for seq in first_seq..=cursor {
            if seq > after {
                let kind = if seq == 201 {
                    "attention"
                } else if seq % 2 == 0 {
                    "request"
                } else {
                    "completion"
                };
                let title = if seq == 201 {
                    "Codex 需要你处理"
                } else {
                    "任务提醒"
                };
                let mut event = json!({
                    "id": format!("event-{seq}"),
                    "sequence": seq,
                    "threadId": "thread",
                    "host": "local",
                    "kind": kind,
                    "title": title,
                    "body": repeated_body,
                });
                if inner.stream == "handoff" {
                    let chat = match seq {
                        502 | 503 => "a".to_owned(),
                        504 => "b".to_owned(),
                        505 | 506 => "c".to_owned(),
                        _ => seq.to_string(),
                    };
                    event["threadId"] = json!(chat);
                    event["kind"] = json!(match seq {
                        501 | 506 => "completion",
                        504 => "attention",
                        _ => "request",
                    });
                    event["title"] = json!("Codex");
                    event["body"] = json!("Private answer");
                    event["unread"] = json!(true);
                    if seq != 504 {
                        event["sessionTitle"] = json!(format!("Chat {chat}"));
                    }
                }
                if inner.age_ms > 0 || inner.seen {
                    event["ageMs"] = json!(inner.age_ms);
                    event["unread"] = json!(!inner.seen);
                }
                events.push(event);
            }
        }
        let summary_kind = if cursor % 2 == 0 {
            "request"
        } else {
            "completion"
        };
        let mut payload = BTreeMap::new();
        payload.insert(
            "clients",
            json!([{
                "id": "claude",
                "enabled": true,
                "unread": inner.unread.unwrap_or(cursor),
            }]),
        );
        payload.insert(
            "summary",
            json!([{
                "provider": "claude",
                "kind": summary_kind,
                "sequence": cursor,
            }]),
        );
        payload.insert("streamId", json!(inner.stream));
        payload.insert("cursor", json!(cursor));
        payload.insert("events", Value::Array(events));
        payload.insert("enabled", json!(true));
        if req.header("X-Bridge-Inbox-Receipt") == Some("request") {
            let receipt = if cursor == 301 { "c" } else { "a" };
            payload.insert("inboxReceipt", json!(receipt.repeat(64)));
            if req.header("X-Bridge-Inbox-Followup") == Some("1") {
                payload.insert("inboxFollowupReceipt", json!("b".repeat(64)));
            }
        }
        if inner.long_poll != 0 {
            let revision = if inner.long_poll == 2 {
                format!("{:032x}", inner.revision)
            } else {
                "f".repeat(32)
            };
            payload.insert("longPoll", json!(60));
            payload.insert("revision", json!(revision));
        }
        if inner.app_update != 0 && req.query_first("appUpdates") == Some("1") {
            payload.insert(
                "appUpdate",
                json!({ "schema": 1, "platform": "iOS", "releases": [] }),
            );
        }
        (inner.status, serde_json::to_vec(&payload).unwrap())
    };
    {
        let mut inner = state.inner.lock().unwrap();
        if let Some(Value::Object(map)) = inner.requests.get_mut(request_index) {
            map.insert("responseBodyBytes".to_string(), json!(body.len()));
        }
    }
    let _ = write_full_response(
        stream,
        "HTTP/1.0",
        status,
        &[
            ("Content-Type", "application/json".to_string()),
            (
                "Set-Cookie",
                "codex_mobile_session=fixture; Path=/; HttpOnly; SameSite=Strict; Max-Age=34560000"
                    .to_string(),
            ),
        ],
        &body,
    );
}

type ReachabilityRequest = (String, Option<String>, Option<String>);

#[derive(Default)]
pub struct ReachabilityState {
    redirect_hits: AtomicBool,
    requests: Mutex<Vec<ReachabilityRequest>>,
    wake: Mutex<bool>,
    condvar: Condvar,
}

impl ReachabilityState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn stop(&self) {
        let mut stopped = self.wake.lock().unwrap();
        *stopped = true;
        self.condvar.notify_all();
    }

    fn wait(&self, duration: Duration) -> bool {
        let guard = self.wake.lock().unwrap();
        let (guard, _) = self
            .condvar
            .wait_timeout_while(guard, duration, |stopped| !*stopped)
            .unwrap();
        !*guard
    }

    pub fn verify(&self) -> Result<()> {
        if self.redirect_hits.load(Ordering::SeqCst) {
            bail!("Probe followed a redirect");
        }
        let requests = self.requests.lock().unwrap();
        if requests
            .iter()
            .any(|(_, cookie, auth)| cookie.is_some() || auth.is_some())
        {
            bail!("Probe sent credentials");
        }
        let count = |route: &str| requests.iter().filter(|(r, _, _)| r == route).count();
        if count("slow") != 2 {
            bail!("Slow read did not use one confirmation");
        }
        if count("timeout") != 2 {
            bail!("Timeout must stop after one confirmation");
        }
        if count("drip") != 2 {
            bail!("Slow streams must obey both attempt and total deadlines");
        }
        if count("error") != 1 {
            bail!("HTTP error must not be retried");
        }
        Ok(())
    }
}

pub fn start_reachability_server() -> Result<(LoopbackServer, Arc<ReachabilityState>)> {
    let state = ReachabilityState::new();
    let handler_state = Arc::clone(&state);
    let stop_state = Arc::clone(&state);
    let server = LoopbackServer::start_with_stop(
        move |mut stream, _port, _stop| {
            let Some(req) = read_http_request(&mut stream) else {
                return;
            };
            let route = req.target.split('/').nth(1).unwrap_or("").to_string();
            handler_state.requests.lock().unwrap().push((
                route.clone(),
                req.header("Cookie").map(str::to_string),
                req.header("Authorization").map(str::to_string),
            ));
            if route == "slow" && !handler_state.wait(Duration::from_millis(4300)) {
                return;
            }
            if matches!(route.as_str(), "timeout" | "cancel")
                && !handler_state.wait(Duration::from_secs(14))
            {
                return;
            }
            if route == "redirect" {
                let _ = write_full_response(
                    &mut stream,
                    "HTTP/1.0",
                    302,
                    &[("Location", "/redirected/api/auth".to_string())],
                    &[],
                );
                return;
            }
            if route == "redirected" {
                handler_state.redirect_hits.store(true, Ordering::SeqCst);
            }
            let body = match route.as_str() {
                "html" => b"<html>Not a gateway</html>".to_vec(),
                "wrong" => b"{\"status\":\"ok\"}".to_vec(),
                "offline" => b"{\"authenticated\":false,\"passwordless\":false,\"instanceId\":\"fixture\",\"relay\":true,\"online\":false}".to_vec(),
                "large" => vec![b'x'; 17_000],
                _ => serde_json::to_vec(&json!({
                    "authenticated": false,
                    "passwordless": false,
                    "instanceId": "fixture",
                }))
                .unwrap(),
            };
            let status = if route == "error" { 503 } else { 200 };
            if write_response_head(
                &mut stream,
                "HTTP/1.0",
                status,
                &[
                    ("Content-Length", body.len().to_string()),
                    ("Connection", "close".to_string()),
                ],
            )
            .is_err()
            {
                return;
            }
            if route == "drip" {
                for byte in body {
                    if stream.write_all(&[byte]).is_err() || stream.flush().is_err() {
                        break;
                    }
                    if !handler_state.wait(Duration::from_millis(900)) {
                        break;
                    }
                }
            } else {
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        },
        move || stop_state.stop(),
    )?;
    Ok((server, state))
}

fn parse_byte_range(raw: &str) -> Option<(usize, usize)> {
    let values = raw.strip_prefix("bytes=")?;
    let (start, end) = values.split_once('-')?;
    Some((start.parse().ok()?, end.parse().ok()?))
}

fn parse_strict_byte_range(raw: &str) -> Option<(usize, usize)> {
    let (start, end) = parse_byte_range(raw)?;
    if raw == format!("bytes={start}-{end}") {
        Some((start, end))
    } else {
        None
    }
}
