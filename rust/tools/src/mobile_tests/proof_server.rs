use super::support::{hmac_sha256_hex, sha256_hex};
use anyhow::{Context, Result};
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_REQUEST_BYTES: usize = 16 * 1024;

struct ProofState {
    delay: Duration,
    forged: bool,
    corrupt: bool,
    requests: Vec<String>,
}

pub struct ProofServer {
    port: u16,
    state: Arc<Mutex<ProofState>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ProofServer {
    pub fn start(secret: &str, device: &str) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).context("bind proof server")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let state = Arc::new(Mutex::new(ProofState {
            delay: Duration::ZERO,
            forged: false,
            corrupt: false,
            requests: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let secret = secret.to_owned();
        let device = device.to_owned();
        let state_for_thread = Arc::clone(&state);
        let stop_for_thread = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !stop_for_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = Arc::clone(&state_for_thread);
                        let secret = secret.clone();
                        let device = device.clone();
                        thread::spawn(move || {
                            let _ = handle(stream, &state, &secret, &device);
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            port,
            state,
            stop,
            thread: Some(thread),
        })
    }

    pub fn target(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn set_phase(&self, delay: Duration, forged: bool, corrupt: bool) {
        let mut state = self.state.lock().unwrap();
        state.delay = delay;
        state.forged = forged;
        state.corrupt = corrupt;
        state.requests.clear();
    }

    pub fn requests(&self) -> Vec<String> {
        self.state.lock().unwrap().requests.clone()
    }
}

impl Drop for ProofServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn handle(
    mut stream: TcpStream,
    state: &Arc<Mutex<ProofState>>,
    secret: &str,
    device: &str,
) -> Result<()> {
    // On macOS the accepted socket inherits the listener's nonblocking mode.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut request = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..count]);
        if request.windows(4).any(|window| window == b"\r\n\r\n")
            || request.len() > MAX_REQUEST_BYTES
        {
            break;
        }
    }
    let text = String::from_utf8_lossy(&request);
    let mut lines = text.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split_whitespace();
    let method = request_line.next().unwrap_or_default();
    let path = request_line.next().unwrap_or_default();
    if method != "GET" {
        return write_response(&mut stream, 405, b"{}");
    }

    let mut has_cookie = false;
    let mut has_authorization = false;
    let mut host = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            if name.eq_ignore_ascii_case("Cookie") {
                has_cookie = true;
            } else if name.eq_ignore_ascii_case("Authorization") {
                has_authorization = true;
            } else if name.eq_ignore_ascii_case("Host") {
                host = Some(value.trim().to_owned());
            }
        }
    }
    if has_cookie || has_authorization {
        return write_response(&mut stream, 403, b"{}");
    }
    let Some(host) = host else {
        return write_response(&mut stream, 400, b"{}");
    };
    let Ok(url) = url::Url::parse(&format!("http://{host}{path}")) else {
        return write_response(&mut stream, 400, b"{}");
    };
    let Some(challenge) = url
        .query_pairs()
        .find(|(key, _)| key == "challenge")
        .map(|(_, value)| value.into_owned())
    else {
        return write_response(&mut stream, 400, b"{}");
    };
    let key = sha256_hex(secret.as_bytes());
    let expected_id = sha256_hex(key.as_bytes());
    let request_id = url
        .query_pairs()
        .find(|(key, _)| key == "id")
        .map(|(_, value)| value.into_owned());
    {
        let mut state = state.lock().unwrap();
        state.requests.push(challenge.clone());
    }
    if request_id.as_deref() != Some(expected_id.as_str()) {
        return write_response(&mut stream, 403, b"{}");
    }

    let (delay, forged, corrupt) = {
        let state = state.lock().unwrap();
        (state.delay, state.forged, state.corrupt)
    };
    let target = format!("http://{host}");
    let mut proof = hmac_sha256_hex(
        key.as_bytes(),
        format!("{device}\n{target}\n{challenge}").as_bytes(),
    );
    if corrupt {
        proof = "0".repeat(64);
    }
    let device_id = if forged {
        "b".repeat(32)
    } else {
        device.to_owned()
    };
    let body = serde_json::to_vec(&json!({"deviceId": device_id, "proof": proof}))?;
    if !delay.is_zero() {
        thread::sleep(delay);
    }
    write_response(&mut stream, 200, &body)
}

fn write_response(stream: &mut TcpStream, status: u16, body: &[u8]) -> Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        _ => "OK",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(port: u16, path: &str, extra_headers: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect proof server");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set read timeout");
        let raw = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra_headers}\r\n");
        stream.write_all(raw.as_bytes()).expect("write request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        response
    }

    fn body_text(response: &str) -> serde_json::Value {
        let (_, body) = response.split_once("\r\n\r\n").expect("HTTP response body");
        serde_json::from_str(body).expect("JSON response")
    }

    #[test]
    fn serves_proofs_records_challenges_and_rejects_credentials() {
        let secret = "fixture-route-secret";
        let device = "a".repeat(32);
        let server = ProofServer::start(secret, &device).expect("start proof server");
        let key = sha256_hex(secret.as_bytes());
        let id = sha256_hex(key.as_bytes());
        let challenge = "1".repeat(64);
        let path = format!("/api/connection/prove?device={device}&id={id}&challenge={challenge}");

        server.set_phase(Duration::ZERO, false, false);
        let response = request(server.port, &path, "");
        assert!(response.starts_with("HTTP/1.1 200"));
        let body = body_text(&response);
        assert_eq!(body["deviceId"], serde_json::Value::String(device.clone()));
        let expected = hmac_sha256_hex(
            key.as_bytes(),
            format!("{device}\nhttp://127.0.0.1:{}\n{challenge}", server.port).as_bytes(),
        );
        assert_eq!(body["proof"], serde_json::Value::String(expected));
        assert_eq!(server.requests(), vec![challenge.clone()]);

        server.set_phase(Duration::ZERO, true, false);
        let forged = body_text(&request(server.port, &path, ""));
        assert_eq!(
            forged["deviceId"],
            serde_json::Value::String("b".repeat(32))
        );

        server.set_phase(Duration::ZERO, false, true);
        let corrupt = body_text(&request(server.port, &path, ""));
        assert_eq!(corrupt["proof"], serde_json::Value::String("0".repeat(64)));

        server.set_phase(Duration::ZERO, false, false);
        let rejected = request(server.port, &path, "Cookie: session=secret\r\n");
        assert!(rejected.starts_with("HTTP/1.1 403"));
        assert!(server.requests().is_empty());
    }
}
