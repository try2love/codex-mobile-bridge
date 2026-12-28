use super::package::{regular, root};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const TLS_ERROR: &str = "HTTPS 证书或 TLS 握手失败；请检查域名、证书和反代配置";

const SERVER_SCRIPT: &str = r#"
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const [certFile, keyFile] = process.argv.slice(1);
const body = '{"instanceId":"tls-test","authenticated":false,"passwordless":false}';
const respond = (req, res) => {
  if (req.url === '/not-found/api/auth') {
    res.writeHead(404, {'content-type': 'text/plain; charset=utf-8'});
    res.end('HTTP 404 Not Found');
    return;
  }
  res.writeHead(200, {'content-type': 'application/json'});
  res.end(body);
};
const local = http.createServer(respond);
const secure = https.createServer({
  cert: fs.readFileSync(certFile),
  key: fs.readFileSync(keyFile),
}, respond);
local.listen(0, '127.0.0.1', () => {
  secure.listen(0, '127.0.0.1', () => {
    process.stdout.write(JSON.stringify({
      httpPort: local.address().port,
      httpsPort: secure.address().port,
    }) + '\n');
  });
});
process.stdin.resume();
process.stdin.on('end', () => {
  secure.close();
  local.close();
  process.exit(0);
});
"#;

struct FixtureServers {
    child: Child,
    http_port: u16,
    https_port: u16,
}

impl FixtureServers {
    fn start(fixtures: &Path) -> Result<Self> {
        let cert = fixtures.join("server.pem");
        let key = fixtures.join("server-key.pem");
        regular(&cert, false)?;
        regular(&key, false)?;
        let mut child = Command::new("node")
            .arg("-e")
            .arg(SERVER_SCRIPT)
            .arg("--")
            .arg(cert)
            .arg(key)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("Failed to launch local TLS fixture server")?;
        let stdout = child.stdout.take().context("Missing TLS fixture stdout")?;
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line)?;
        let ports: Value = serde_json::from_str(line.trim())
            .with_context(|| format!("Invalid TLS fixture port payload: {line}"))?;
        let http_port = u16::try_from(ports["httpPort"].as_u64().context("Missing httpPort")?)?;
        let https_port = u16::try_from(ports["httpsPort"].as_u64().context("Missing httpsPort")?)?;
        Ok(Self {
            child,
            http_port,
            https_port,
        })
    }
}

impl Drop for FixtureServers {
    fn drop(&mut self) {
        let _ = self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn probe(
    runtime: &Path,
    directory: &Path,
    http_port: u16,
    url: &str,
    ssl_cert_file: &Path,
    ssl_cert_dir: &Path,
) -> Result<Value> {
    let preferences = json!({
        "port": http_port,
        "lan": true,
        "connections": [{
            "id": "probe",
            "name": "TLS test",
            "enabled": true,
            "accessMode": "nas",
            "publicUrl": url,
            "proxyUpstream": format!("http://192.0.2.1:{http_port}"),
        }],
    });
    fs::write(
        directory.join("desktop.json"),
        serde_json::to_vec(&preferences)?,
    )?;
    let mut child = Command::new(runtime)
        .args(["check-entry", "--data-dir"])
        .arg(directory)
        .env("SSL_CERT_FILE", ssl_cert_file)
        .env("SSL_CERT_DIR", ssl_cert_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Failed to execute {}", runtime.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(br#"{"id":"probe"}"#)?;
    }
    let started = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if started.elapsed() >= Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("HTTPS runtime probe timed out: {}", runtime.display());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output()?;
    let code = output.status.code().unwrap_or(-1);
    ensure!(
        matches!(code, 0 | 1),
        "Runtime exited {code}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).with_context(|| {
        format!(
            "Invalid runtime JSON stdout: {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

pub fn verify_with_public_endpoint(runtime: &Path, public_url: Option<&str>) -> Result<()> {
    regular(runtime, false)?;
    let repo_root = root();
    let fixtures = repo_root.join("tests/fixtures/tls");
    let ca = fixtures.join("ca.pem");
    regular(&ca, false)?;
    let tmp_parent = repo_root.join(".tmp");
    fs::create_dir_all(&tmp_parent)?;
    regular(&tmp_parent, true)?;
    let temp = tempfile::Builder::new()
        .prefix("https-package-")
        .tempdir_in(&tmp_parent)?;
    let directory = temp.path();
    let servers = FixtureServers::start(&fixtures)?;

    fs::write(
        directory.join("gateway-control.json"),
        serde_json::to_vec(&json!({
            "pid": std::process::id(),
            "instanceId": "tls-test",
        }))?,
    )?;
    let empty = directory.join("empty-certs");
    fs::create_dir(&empty)?;
    let missing_cert = empty.join("missing.pem");

    let owned_public;
    let public_target = match public_url {
        Some(url) => url,
        None => {
            owned_public = "https://pypi.org".to_owned();
            &owned_public
        }
    };
    let public_cert = if public_url.is_some() {
        ca.as_path()
    } else {
        missing_cert.as_path()
    };
    let public = probe(
        runtime,
        directory,
        servers.http_port,
        public_target,
        public_cert,
        &empty,
    )?;
    ensure!(
        public["ok"] == false
            && public["error"]
                .as_str()
                .is_some_and(|text| text.contains("HTTP 404")),
        "Unexpected public HTTPS probe result: {public}"
    );
    println!("PASS: public HTTPS with default OpenSSL certificate paths unavailable");

    let localhost_url = format!("https://localhost:{}", servers.https_port);
    let untrusted = probe(
        runtime,
        directory,
        servers.http_port,
        &localhost_url,
        &missing_cert,
        &empty,
    )?;
    ensure!(
        untrusted["ok"] == false && untrusted["error"].as_str() == Some(TLS_ERROR),
        "Untrusted certificate was not rejected: {untrusted}"
    );
    println!("PASS: untrusted certificate rejected");

    let trusted = probe(
        runtime,
        directory,
        servers.http_port,
        &localhost_url,
        &ca,
        &empty,
    )?;
    ensure!(
        trusted["ok"] == true,
        "Explicit custom CA failed: {trusted}"
    );

    let ip_url = format!("https://127.0.0.1:{}", servers.https_port);
    let mismatch = probe(runtime, directory, servers.http_port, &ip_url, &ca, &empty)?;
    ensure!(
        mismatch["ok"] == false && mismatch["error"].as_str() == Some(TLS_ERROR),
        "Hostname mismatch was not rejected: {mismatch}"
    );
    println!("PASS: explicit custom CA works; incorrect hostname rejected");
    Ok(())
}

pub fn verify(runtime: &Path) -> Result<()> {
    verify_with_public_endpoint(runtime, None)
}
