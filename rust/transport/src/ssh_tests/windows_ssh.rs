//! This host runs the production transport against the private Debian sshd.
use super::Remote;
use crate::HelperArtifact;
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::Path, process::Command};

#[path = "ssh_terminal_fixture.rs"]
mod fixture;

fn config_path(path: &Path) -> Result<String> {
    let text = path.to_str().context("non-UTF-8 fixture path")?;
    ensure!(!text.chars().any(|c| c.is_control() || c == '"'));
    Ok(format!("\"{}\"", text.replace('\\', "/")))
}

fn private_key(path: &Path, system: &Path) -> Result<()> {
    let identity = Command::new(system.join("whoami.exe"))
        .args(["/user", "/fo", "csv", "/nh"])
        .output()?;
    ensure!(identity.status.success(), "cannot identify the test user");
    let text = String::from_utf8(identity.stdout)?;
    let sid = text
        .trim()
        .rsplit(',')
        .next()
        .map(|s| s.trim_matches('"'))
        .filter(|s| {
            s.starts_with("S-1-")
                && s.bytes()
                    .all(|b| b == b'S' || b == b'-' || b.is_ascii_digit())
        })
        .context("invalid current user SID")?;
    let result = Command::new(system.join("icacls.exe"))
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &format!("*{sid}:F")])
        .output()?;
    ensure!(
        result.status.success(),
        "cannot restrict the temporary SSH key"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires the private WSL OpenSSH fixture; use smoke-rust-windows-ssh.ps1"]
async fn terminal_native_windows_ssh_preserves_receipts_and_cleans_up() -> Result<()> {
    let root = env::var_os("CMB_TERMINAL_SSH_FIXTURE").context("missing private SSH fixture")?;
    let root = Path::new(&root);
    let remote_root = env::var("CMB_TERMINAL_SSH_REMOTE_ROOT")?;
    let proc_root =
        env::var_os("CMB_TERMINAL_SSH_PROC_ROOT").context("missing WSL process identity view")?;
    let system_root = env::var_os("SystemRoot").context("missing Windows system directory")?;
    let system = Path::new(&system_root).join("System32");
    let ssh = system.join("OpenSSH/ssh.exe");
    let version = Command::new(&ssh).arg("-V").output()?;
    ensure!(version.status.success());
    let version = String::from_utf8(version.stderr)?;
    ensure!(
        version.starts_with("OpenSSH_for_Windows_"),
        "expected the native Windows SSH client"
    );
    println!("Native client: {}", version.trim());

    // Windows OpenSSH checks Windows ACLs. Copy only the test key to a private
    // Windows temporary file instead of relaxing checks on WSL or user files.
    let local = tempfile::tempdir()?;
    let key = local.path().join("client");
    let known = local.path().join("known_hosts");
    let config = local.path().join("config");
    fs::copy(root.join("client"), &key)?;
    private_key(&key, &system)?;
    let pinned = fs::read_to_string(root.join("known_hosts"))?;
    fs::write(&known, &pinned)?;
    let source = fs::read_to_string(root.join("ssh_config"))?;
    let mut config_text = String::new();
    for line in source.lines() {
        if line.trim_start().starts_with("IdentityFile ") {
            config_text.push_str(&format!(" IdentityFile {}\n", config_path(&key)?));
        } else if line.trim_start().starts_with("UserKnownHostsFile ") {
            config_text.push_str(&format!(" UserKnownHostsFile {}\n", config_path(&known)?));
        } else {
            config_text.push_str(line);
            config_text.push('\n');
        }
    }
    fs::write(&config, config_text)?;
    let thread = fs::read_to_string(root.join("thread"))?.parse()?;
    let artifact = HelperArtifact::load_linux_x64(root.join("artifact"))?;
    let mut remote = Remote::ssh("terminal-fixture", &artifact)?;
    remote.ssh_test = Some((ssh, config));

    let host = pinned
        .split_whitespace()
        .next()
        .context("missing host pin")?;
    fs::write(
        &known,
        format!("{host} {}", fs::read_to_string(root.join("client.pub"))?),
    )?;
    ensure!(
        remote.terminal_channel(thread).await.is_err(),
        "a mismatched host key was accepted"
    );
    fs::write(&known, pinned)?;
    fixture::exercise(&remote, thread, root, &remote_root, Path::new(&proc_root)).await?;
    println!(
        "Windows SSH PTY, command output, exit code, stop, close and disconnect cleanup passed."
    );
    Ok(())
}
