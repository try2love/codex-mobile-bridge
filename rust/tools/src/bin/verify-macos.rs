//! Verify a formal distribution, not the unsigned Rust preview ZIP.
#[path = "../desktop_package/mod.rs"]
mod package;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
#[path = "../desktop_package/archive.rs"]
mod archive;
#[path = "../desktop_package/https.rs"]
mod https;
use archive::{digest, single, timed};
use package::{regular, root};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
const PRODUCT: &str = "io.github.try2love.codexmobilebridge";
const STARTER: &str = "CMBZCodePipeStarter";
const STARTER_ID: &str = "io.github.try2love.codexmobilebridge.zcode-pipe-starter";
const BROKER: &str = "Contents/Resources/gateway/codex-mobile-gateway";
const KEY: &str = include_str!("../../../../desktop/features/updates/update-public-key.pem");

fn check(cmd: &mut Command) -> Result<()> {
    ensure!(cmd.status()?.success(), "{:?} failed", cmd.get_program());
    Ok(())
}
fn read(cmd: &mut Command, stderr: bool) -> Result<String> {
    let output = cmd.output()?;
    ensure!(output.status.success(), "{:?} failed", cmd.get_program());
    Ok(
        String::from_utf8(if stderr { output.stderr } else { output.stdout })?
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
    )
}
fn plist(file: &Path, key: &str, kind: &str) -> Result<String> {
    read(
        Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-expect", kind, "-o", "-", "--"])
            .arg(file),
        false,
    )
}
fn hashes(path: &Path, identifier: &str) -> Result<Vec<(String, String)>> {
    check(
        Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--strict",
                &format!("-R=identifier \"{identifier}\""),
            ])
            .arg(path),
    )?;
    let arches = read(Command::new("/usr/bin/lipo").arg("-archs").arg(path), false)?;
    let mut values = Vec::new();
    for arch in arches.split_whitespace() {
        ensure!(
            matches!(arch, "arm64" | "x86_64"),
            "Unexpected architecture"
        );
        let output = read(
            Command::new("/usr/bin/codesign")
                .args(["--display", "--arch", arch, "--verbose=4"])
                .arg(path),
            true,
        )?;
        let hash = output
            .lines()
            .find_map(|s| s.strip_prefix("CDHash="))
            .context("Missing CDHash")?;
        ensure!(
            hash.len() == 40
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "Invalid CDHash"
        );
        values.push((arch.to_owned(), hash.to_owned()));
    }
    ensure!((1..=2).contains(&values.len()), "Invalid architecture list");
    Ok(values)
}
fn verify_binding(helper: &Path, broker: &[(String, String)]) -> Result<()> {
    let info = helper.join("Contents/Info.plist");
    ensure!(
        plist(&info, "CFBundleIdentifier", "string")? == STARTER_ID
            && plist(&info, "CFBundleExecutable", "string")? == STARTER
            && plist(&info, "LSUIElement", "bool")? == "true"
            && plist(&info, "CMBGatewayBrokerCDHashes", "array")? == broker.len().to_string(),
        "Unexpected launcher metadata"
    );
    for (i, (_, hash)) in broker.iter().enumerate() {
        let data = plist(&info, &format!("CMBGatewayBrokerCDHashes.{i}"), "data")?;
        ensure!(
            hex::encode(STANDARD.decode(data)?) == *hash,
            "Launcher does not match signed broker"
        );
    }
    check(
        Command::new("/usr/bin/lipo")
            .arg(helper.join("Contents/MacOS").join(STARTER))
            .arg("-verify_arch")
            .args(broker.iter().map(|a| &a.0)),
    )?;
    check(
        Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--strict",
                &format!("-R=identifier \"{STARTER_ID}\""),
            ])
            .arg(helper),
    )
}
fn signed_record(envelope: &Value, key: &str) -> Result<Value> {
    let payload = envelope["payload"].as_str().context("Missing payload")?;
    let bytes = STANDARD.decode(payload)?;
    let signature = envelope["signature"]
        .as_str()
        .context("Missing signature")?;
    ensure!(
        STANDARD.decode(signature)?.len() == 64,
        "Invalid signature length"
    );
    // Same Ed25519 implementation as the signing hook. No private key is needed.
    check(Command::new("node").args(["-e",r#"const crypto=require('node:crypto'); const [pub,msg,sig]=process.argv.slice(1); const key=crypto.createPublicKey(Buffer.from(pub,'base64')); if(key.asymmetricKeyType!=='ed25519'||!crypto.verify(null,Buffer.from(msg,'base64'),key,Buffer.from(sig,'base64')))process.exit(1);"#,"--",&STANDARD.encode(key),payload,signature]))?;
    Ok(serde_json::from_slice(&bytes)?)
}
type ComponentProof<'a> = (&'a str, &'a Path, &'a [(String, String)]);
fn validate_record(
    record: &Value,
    version: &Value,
    components: [ComponentProof<'_>; 2],
) -> Result<()> {
    ensure!(
        record["schema"] == 1
            && record["purpose"] == "cmb-zcode-local-components"
            && record["product"] == PRODUCT
            && version.as_str().is_some_and(|v| !v.is_empty())
            && record["version"] == *version,
        "Publisher proof belongs to another product or version"
    );
    for (name, path, hashes) in components {
        let component = &record["components"][name];
        ensure!(
            component["sha256"] == digest(path)?
                && component["cdhashes"]
                    == serde_json::json!(hashes.iter().map(|v| &v.1).collect::<Vec<_>>()),
            "Invalid {name} proof"
        );
    }
    Ok(())
}
fn contained(app: &Path, path: &Path, dir: bool) -> Result<()> {
    regular(path, dir)?;
    ensure!(
        fs::canonicalize(path)? == path && path.starts_with(app),
        "Package path is not canonical: {}",
        path.display()
    );
    Ok(())
}
fn architecture(arch: &str, metadata: &Value) -> Result<&'static str> {
    ensure!(
        metadata["platform"] == "darwin" && metadata["arch"] == arch,
        "Wrong bundle target"
    );
    match arch {
        "arm64" => Ok("arm64"),
        "x64" => Ok("x86_64"),
        _ => bail!("Invalid architecture"),
    }
}
fn verify(app: &Path, arch: &str) -> Result<()> {
    regular(app, true)?;
    let app = fs::canonicalize(app)?;
    let resources = app.join("Contents/Resources");
    let version = resources.join("update-version.json");
    contained(&app, &version, false)?;
    let meta: Value = serde_json::from_slice(&fs::read(version)?)?;
    let native = architecture(arch, &meta)?;
    let info = app.join("Contents/Info.plist");
    contained(&app, &info, false)?;
    let product = plist(&info, "CFBundleIdentifier", "string")?;
    ensure!(
        product == PRODUCT || product == format!("{PRODUCT}.test"),
        "Unexpected product"
    );
    let name = plist(&info, "CFBundleExecutable", "string")?;
    ensure!(
        Path::new(&name).file_name() == Some(name.as_ref()),
        "Expected executable basename"
    );
    let executable = app.join("Contents/MacOS").join(name);
    let runtime = app.join(BROKER);
    let internal = resources.join("gateway/_internal");
    let cloud = internal.join("cloudflared/cloudflared");
    contained(&app, &internal.join("cloudflared/LICENSE"), false)?;
    let helpers = [
        "claude-bridge-helper",
        "zcode-bridge-helper",
        "update-launcher",
    ]
    .map(|s| internal.join("client-helpers").join(s));
    for file in [&executable, &runtime, &cloud].into_iter().chain(&helpers) {
        contained(&app, file, false)?;
        check(
            Command::new("/usr/bin/lipo")
                .arg(file)
                .args(["-verify_arch", native]),
        )?;
    }
    check(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict", "--verbose=2"])
            .arg(&app),
    )?;
    check(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--verbose=2"])
            .arg(&runtime),
    )?;
    let helper = app.join("Contents/Helpers/CMBZCodePipeStarter.app");
    if product == PRODUCT || helper.try_exists()? {
        contained(&app, &helper, true)?;
        let starter = helper.join("Contents/MacOS").join(STARTER);
        contained(&app, &starter, false)?;
        let broker_hashes = hashes(&runtime, "codex-mobile-gateway")?;
        verify_binding(&helper, &broker_hashes)?;
        if product == PRODUCT {
            let proof = resources.join("zcode-pipe-identity.json");
            contained(&app, &proof, false)?;
            ensure!(fs::metadata(&proof)?.len() <= 16384, "Oversized proof");
            let record = signed_record(&serde_json::from_slice(&fs::read(proof)?)?, KEY)?;
            let starter_hashes = hashes(&starter, STARTER_ID)?;
            validate_record(
                &record,
                &meta["version"],
                [
                    ("broker", &runtime, &broker_hashes),
                    ("starter", &starter, &starter_hashes),
                ],
            )?;
        }
    }
    timed(Command::new(cloud).arg("--version"), 10)?;
    for path in helpers {
        check(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&path),
        )?;
        timed(Command::new(path).arg("--self-check"), 10)?;
    }
    timed(
        Command::new(&runtime).arg("--help").stdout(Stdio::null()),
        30,
    )?;
    https::verify(&runtime)?;
    println!(
        "PASS: macOS {arch}, app signature, nested code and bundled runtime; notarization not checked."
    );
    Ok(())
}
fn copy_dmg(artifact: &Path, destination: &Path) -> Result<()> {
    let mount = destination.join("mounted");
    fs::create_dir(&mount)?;
    check(
        Command::new("/usr/bin/hdiutil")
            .arg("attach")
            .arg(artifact)
            .args(["-readonly", "-nobrowse", "-mountpoint"])
            .arg(&mount),
    )?;
    let result = (|| -> Result<()> {
        ensure!(
            fs::read_link(mount.join("Applications"))? == Path::new("/Applications"),
            "Invalid Applications shortcut"
        );
        let app = single(&mount, ".app", true)?;
        check(
            Command::new("/usr/bin/ditto")
                .arg(&app)
                .arg(destination.join(app.file_name().unwrap())),
        )
    })();
    check(Command::new("/usr/bin/hdiutil").arg("detach").arg(mount))?;
    result
}
fn arguments(args: &[String]) -> Result<(PathBuf, String)> {
    let default = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => "",
    };
    let (path, arch) = match args {
        [path] => (path, default),
        [flag, arch, path] if flag == "--arch" => (path, arch.as_str()),
        [path, flag, arch] if flag == "--arch" => (path, arch.as_str()),
        _ => bail!("Usage: verify-macos <app|dmg|zip> [--arch arm64|x64]"),
    };
    ensure!(matches!(arch, "arm64" | "x64"), "Expected CPU architecture");
    Ok((path.into(), arch.into()))
}
fn main() -> Result<()> {
    let (artifact, arch) = arguments(&std::env::args().skip(1).collect::<Vec<_>>())?;
    ensure!(cfg!(target_os = "macos"), "This check requires macOS");
    let artifact = fs::canonicalize(artifact)?;
    let suffix = artifact
        .extension()
        .and_then(|s| s.to_str())
        .context("Expected .app, DMG or ZIP")?;
    if suffix == "app" {
        return verify(&artifact, &arch);
    }
    regular(&artifact, false)?;
    let parent = root().join(".tmp");
    fs::create_dir_all(&parent)?;
    regular(&parent, true)?;
    let temp = tempfile::Builder::new()
        .prefix("macos-package-")
        .tempdir_in(parent)?;
    match suffix {
        "dmg" => copy_dmg(&artifact, temp.path())?,
        "zip" => check(
            Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(artifact)
                .arg(temp.path()),
        )?,
        _ => bail!("Expected .app, DMG or ZIP"),
    };
    verify(&single(temp.path(), ".app", true)?, &arch)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn one_bundle_only() -> Result<()> {
        let d = tempfile::tempdir()?;
        assert!(single(d.path(), ".app", true).is_err());
        let one = d.path().join("One.app");
        fs::create_dir(&one)?;
        assert_eq!(single(d.path(), ".app", true)?, one);
        fs::create_dir(d.path().join("Two.app"))?;
        assert!(single(d.path(), ".app", true).is_err());
        Ok(())
    }
    #[test]
    fn target_and_arguments() -> Result<()> {
        let metadata = json!({"platform":"darwin","arch":"x64"});
        assert_eq!(architecture("x64", &metadata)?, "x86_64");
        assert!(architecture("arm64", &metadata).is_err());
        assert!(architecture("x64", &json!({"platform":"linux","arch":"x64"})).is_err());
        assert_eq!(
            arguments(&["app 1.dmg".into(), "--arch".into(), "arm64".into()])?.1,
            "arm64"
        );
        assert!(arguments(&["x".into(), "--arch".into(), "arm".into()]).is_err());
        Ok(())
    }
    #[test]
    fn publisher_binds_product_version_and_files() -> Result<()> {
        let d = tempfile::tempdir()?;
        let a = d.path().join("broker");
        let b = d.path().join("starter");
        fs::write(&a, "one")?;
        fs::write(&b, "two")?;
        let hashes = [("arm64".into(), "c".repeat(40))];
        let components = [
            ("broker", a.as_path(), hashes.as_slice()),
            ("starter", b.as_path(), hashes.as_slice()),
        ];
        let mut record = json!({"schema":1,"purpose":"cmb-zcode-local-components","product":PRODUCT,"version":"1","components":{"broker":{"sha256":digest(&a)?,"cdhashes":["c".repeat(40)]},"starter":{"sha256":digest(&b)?,"cdhashes":["c".repeat(40)]}}});
        validate_record(&record, &json!("1"), components)?;
        assert!(validate_record(&record, &json!("2"), components).is_err());
        record["product"] = json!("other");
        assert!(validate_record(&record, &json!("1"), components).is_err());
        record["product"] = json!(PRODUCT);
        fs::write(&b, "tampered")?;
        assert!(validate_record(&record, &json!("1"), components).is_err());
        Ok(())
    }
    #[test]
    fn signed_bytes_must_match() -> Result<()> {
        let data=read(Command::new("node").args(["-e",r#"const c=require('node:crypto'),{publicKey,privateKey}=c.generateKeyPairSync('ed25519'),msg=Buffer.from('{\"schema\":1}');console.log(JSON.stringify({key:publicKey.export({type:'spki',format:'pem'}),payload:msg.toString('base64'),signature:c.sign(null,msg,privateKey).toString('base64')}))"#]),false)?;
        let mut envelope: Value = serde_json::from_str(&data)?;
        let key = envelope["key"].as_str().unwrap().to_owned();
        assert_eq!(signed_record(&envelope, &key)?["schema"], 1);
        assert!(signed_record(&envelope, KEY).is_err());
        envelope["payload"] = json!(STANDARD.encode("{}"));
        assert!(signed_record(&envelope, &key).is_err());
        Ok(())
    }
    #[test]
    fn https_preflight_verifies_ca_and_hostname_without_python() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = dir.path().join("mock-runtime.cjs");
        fs::write(
            &script,
            r#"const fs = require('node:fs');
const https = require('node:https');
const tls = require('node:tls');
const path = require('node:path');
const dataDir = process.argv[4];
const prefs = JSON.parse(fs.readFileSync(path.join(dataDir, 'desktop.json'), 'utf8'));
const target = new URL(prefs.connections[0].publicUrl + '/api/auth');
const certFile = process.env.SSL_CERT_FILE || '';
const ca = fs.existsSync(certFile) ? fs.readFileSync(certFile) : undefined;
const tlsError = 'HTTPS 证书或 TLS 握手失败；请检查域名、证书和反代配置';
const req = https.get(target, {
  ca: ca ? [ca] : [],
  family: 4,
  rejectUnauthorized: true,
  checkServerIdentity: (host, cert) => tls.checkServerIdentity(host, cert),
}, res => {
  res.resume();
  res.on('end', () => {
    if (res.statusCode !== 200) {
      process.stdout.write(JSON.stringify({ok: false, error: `HTTP ${res.statusCode}`}), () => process.exit(1));
      return;
    }
    process.stdout.write(JSON.stringify({ok: true}), () => process.exit(0));
  });
});
req.on('error', () => {
  process.stdout.write(JSON.stringify({ok: false, error: tlsError}), () => process.exit(1));
});"#,
        )?;
        let launcher = if cfg!(windows) {
            let cmd = dir.path().join("mock-runtime.cmd");
            fs::write(&cmd, format!("@node \"{}\" %*\r\n", script.display()))?;
            cmd
        } else {
            let sh = dir.path().join("mock-runtime.sh");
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
        let fixtures = root().join("tests/fixtures/tls");
        let probe_server = Command::new("node")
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
        let mut child = probe_server;
        let mut port_line = String::new();
        {
            use std::io::{BufRead, BufReader};
            let out = child.stdout.take().context("missing stdout")?;
            BufReader::new(out).read_line(&mut port_line)?;
        }
        let port: u16 = port_line.trim().parse()?;
        let result = https::verify_with_public_endpoint(
            &launcher,
            Some(&format!("https://localhost:{port}")),
        );
        let _ = child.kill();
        let _ = child.wait();
        result
    }
}
