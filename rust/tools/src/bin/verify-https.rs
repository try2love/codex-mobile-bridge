//! Exercise the packaged HTTPS preflight without login grants or notifications.
#[path = "../desktop_package/https.rs"]
mod https;
#[path = "../desktop_package/mod.rs"]
mod package;

use anyhow::{Context, Result, bail, ensure};
use std::{env, fs, path::PathBuf};

fn main() -> Result<()> {
    let usage = "Usage: verify-https [--public-url URL] <runtime>";
    let mut args = env::args().skip(1);
    let mut public_url: Option<String> = None;
    let mut runtime: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{usage}");
                return Ok(());
            }
            "--public-url" => {
                public_url = Some(args.next().context("missing --public-url value")?);
            }
            other if other.starts_with("--public-url=") => {
                public_url = Some(other["--public-url=".len()..].to_owned());
            }
            other if !other.starts_with('-') && runtime.is_none() => {
                runtime = Some(PathBuf::from(other));
            }
            _ => bail!("{usage}"),
        }
    }
    let runtime = runtime.context(usage)?;
    ensure!(!runtime.as_os_str().is_empty(), "{usage}");
    let resolved = fs::canonicalize(&runtime)
        .with_context(|| format!("missing runtime: {}", runtime.display()))?;
    match public_url.as_deref() {
        Some(url) => https::verify_with_public_endpoint(&resolved, Some(url)),
        None => https::verify(&resolved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn isolated_https_preflight_validates_ca_untrusted_and_hostname_mismatch() -> Result<()> {
        let root = package::root();
        let tmp_parent = root.join(".tmp");
        fs::create_dir_all(&tmp_parent)?;
        let temp = tempfile::tempdir_in(&tmp_parent)?;
        let script = temp.path().join("probe.js");
        fs::write(
            &script,
            r#"const fs = require('node:fs');
const https = require('node:https');
const http = require('node:http');
const idx = process.argv.indexOf('--data-dir');
const dir = process.argv[idx + 1];
const prefs = JSON.parse(fs.readFileSync(dir + '/desktop.json', 'utf8'));
const target = new URL('/api/auth', prefs.connections[0].publicUrl);
const certFile = process.env.SSL_CERT_FILE;
const ca = certFile && fs.existsSync(certFile) ? fs.readFileSync(certFile) : undefined;
const mod = target.protocol === 'https:' ? https : http;
const opts = target.protocol === 'https:' ? { ca, rejectUnauthorized: true, family: 4 } : {};
if (target.protocol === 'https:' && !ca) {
  console.log(JSON.stringify({ ok: false, error: 'HTTPS 证书或 TLS 握手失败；请检查域名、证书和反代配置' }));
  process.exit(1);
}
const req = mod.get(target, opts, res => {
  res.resume();
  res.on('end', () => {
    if (res.statusCode !== 200) {
      console.log(JSON.stringify({ ok: false, error: 'HTTP ' + res.statusCode }));
      process.exit(1);
    }
    console.log(JSON.stringify({ ok: true }));
    process.exit(0);
  });
});
req.on('error', () => {
  console.log(JSON.stringify({ ok: false, error: 'HTTPS 证书或 TLS 握手失败；请检查域名、证书和反代配置' }));
  process.exit(1);
});
"#,
        )?;
        let launcher = if cfg!(windows) {
            let cmd = temp.path().join("runtime.cmd");
            fs::write(
                &cmd,
                format!("@echo off\r\nnode \"{}\" %*\r\n", script.display()),
            )?;
            cmd
        } else {
            let sh = temp.path().join("runtime");
            fs::write(
                &sh,
                format!("#!/bin/sh\nexec node \"{}\" \"$@\"\n", script.display()),
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&sh, fs::Permissions::from_mode(0o755))?;
            }
            sh
        };

        let fixtures = root.join("tests/fixtures/tls");
        let mut child = Command::new("node")
            .args([
                "-e",
                r#"const fs=require('node:fs'),https=require('node:https');
const s=https.createServer({cert:fs.readFileSync(process.argv[1]),key:fs.readFileSync(process.argv[2])},(req,res)=>{res.writeHead(404);res.end('missing');});
s.listen(0,'127.0.0.1',()=>{console.log(s.address().port);});
setTimeout(()=>process.exit(0),15000);"#,
            ])
            .arg(fixtures.join("server.pem"))
            .arg(fixtures.join("server-key.pem"))
            .stdout(Stdio::piped())
            .spawn()?;
        let port: u16 = {
            use std::io::{BufRead, BufReader};
            let out = child.stdout.take().context("missing stdout")?;
            let mut line = String::new();
            BufReader::new(out).read_line(&mut line)?;
            line.trim().parse()?
        };
        let result = https::verify_with_public_endpoint(
            &launcher,
            Some(&format!("https://localhost:{port}")),
        );
        let _ = child.kill();
        let _ = child.wait();
        result
    }
}
