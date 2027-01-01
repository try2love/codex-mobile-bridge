//! Explicit OpenSSH acceptance: private keys, pinned host key and isolated stores.
use super::*;
use bridge_transport::{HelperArtifact, Remote};
use sha2::{Digest, Sha256};
use std::{
    net::{Ipv4Addr, TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
};

const TEST: &str = "ssh::terminal_real_ssh_loopback_preserves_receipts_and_cleans_up";
const WINDOWS_TEST: &str =
    "target::windows_ssh::terminal_native_windows_ssh_preserves_receipts_and_cleans_up";

async fn windows_path(path: &Path) -> Result<String> {
    let result = Command::new("wslpath").arg("-w").arg(path).output().await?;
    ensure!(result.status.success(), "cannot map the WSL fixture path");
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', "'\"'\"'"))
}
fn executable(path: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    fs::write(path, bytes)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}
#[path = "../../../transport/src/ssh_tests/ssh_terminal_fixture.rs"]
mod fixture;

async fn exercise(root: &Path) -> Result<()> {
    let thread = fs::read_to_string(root.join("thread"))?.parse()?;
    let artifact = HelperArtifact::load_linux_x64(root.join("artifact"))?;
    let remote = Remote::ssh("terminal-fixture", &artifact)?;
    fixture::exercise(
        &remote,
        thread,
        root,
        root.to_str().unwrap(),
        Path::new("/proc"),
    )
    .await
}

pub(super) fn process_identity(pid: &str) -> Option<String> {
    fixture::process_identity(Path::new("/proc"), pid).expect("read process identity")
}

#[tokio::test]
#[ignore = "requires local OpenSSH server; runs only a private loopback listener"]
async fn terminal_real_ssh_loopback_preserves_receipts_and_cleans_up() -> Result<()> {
    if let Some(root) = std::env::var_os("CMB_TERMINAL_SSH_FIXTURE") {
        return exercise(Path::new(&root)).await;
    }
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let remote_home = root.join("remote");
    let (thread, database) = seed(&remote_home)?;
    drop(database);
    fs::write(root.join("thread"), thread.to_string())?;
    for name in ["client", "host"] {
        ensure!(
            Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(root.join(name))
                .status()
                .await?
                .success()
        );
    }
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port();
    let user = Command::new("id").arg("-un").output().await?;
    ensure!(user.status.success());
    let user = String::from_utf8(user.stdout)?.trim().to_owned();
    let host_key = fs::read_to_string(root.join("host.pub"))?;
    fs::write(
        root.join("known_hosts"),
        format!("[127.0.0.1]:{port} {host_key}"),
    )?;
    executable(
        &root.join("remote-shell"),
        format!(
            "#!/bin/sh\nexport HOME={} CODEX_HOME={}\nexec /bin/sh -c \"$SSH_ORIGINAL_COMMAND\"\n",
            quote(&remote_home),
            quote(&remote_home.join("home"))
        ),
    )?;
    fs::write(
        root.join("sshd_config"),
        format!(
            "ListenAddress 127.0.0.1\nPort {port}\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nStrictModes no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nAllowUsers {user}\nForceCommand {}\n",
            root.join("host").display(),
            root.join("sshd.pid").display(),
            root.join("client.pub").display(),
            root.join("remote-shell").display()
        ),
    )?;
    fs::write(
        root.join("ssh_config"),
        format!(
            "Host terminal-fixture\n HostName 127.0.0.1\n Port {port}\n User {user}\n IdentityFile {}\n UserKnownHostsFile {}\n IdentitiesOnly yes\n",
            root.join("client").display(),
            root.join("known_hosts").display()
        ),
    )?;
    let bin = root.join("bin");
    fs::create_dir(&bin)?;
    executable(
        &bin.join("ssh"),
        format!(
            "#!/bin/sh\nexec /usr/bin/ssh -F {} \"$@\"\n",
            quote(&root.join("ssh_config"))
        ),
    )?;
    let bytes = fs::read(env!("CARGO_BIN_EXE_bridge-remote"))?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let version = env!("CARGO_PKG_VERSION");
    let artifact = root.join("artifact");
    fs::create_dir(&artifact)?;
    executable(&artifact.join("bridge-remote"), &bytes)?;
    fs::write(artifact.join("bridge-remote.manifest.json"),json!({"formatVersion":1,"version":version,"platform":"linux","architecture":"x86_64","executable":"bridge-remote","sha256":digest,"size":bytes.len()}).to_string())?;
    let cache = remote_home.join(format!(".cache/codex-mobile-bridge/{version}-{digest}"));
    fs::create_dir_all(&cache)?;
    executable(&cache.join("bridge-remote"), &bytes)?;
    let log = fs::File::create(root.join("sshd.log"))?;
    let mut daemon = Command::new("/usr/sbin/sshd")
        .args(["-D", "-e", "-f"])
        .arg(root.join("sshd_config"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log))
        .kill_on_drop(true)
        .spawn()?;
    let result = async {
        timeout(Duration::from_secs(6), async {
            while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err() {
                ensure!(
                    daemon.try_wait()?.is_none(),
                    "isolated sshd failed: {}",
                    fs::read_to_string(root.join("sshd.log"))?
                );
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        let (mut client, expected) = if let Some(executable) =
            std::env::var_os("CMB_TERMINAL_SSH_WINDOWS_TEST")
        {
            let mut client = Command::new(executable);
            client
                .env("CMB_TERMINAL_SSH_FIXTURE", windows_path(root).await?)
                .env("CMB_TERMINAL_SSH_REMOTE_ROOT", root)
                .env("CMB_TERMINAL_SSH_PROC_ROOT", windows_path(Path::new("/proc")).await?)
                .env("WSLENV", format!("{}:CMB_TERMINAL_SSH_FIXTURE/w:CMB_TERMINAL_SSH_REMOTE_ROOT/w:CMB_TERMINAL_SSH_PROC_ROOT/w",
                    std::env::var("WSLENV").unwrap_or_default()));
            (client, WINDOWS_TEST)
        } else {
            let mut client = Command::new(std::env::current_exe()?);
            client
                .env("CMB_TERMINAL_SSH_FIXTURE", root)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
            (client, TEST)
        };
        let child = timeout(Duration::from_secs(90), client
            .args(["--ignored", "--exact", expected, "--nocapture"])
            .kill_on_drop(true)
            .output()).await??;
        ensure!(
            String::from_utf8_lossy(&child.stdout).contains(&format!("test {expected} ... ok")),
            "SSH child test did not pass: {} {} daemon: {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr),
            fs::read_to_string(root.join("sshd.log"))?
        );
        print!("{}", String::from_utf8_lossy(&child.stdout));
        ensure!(
            child.status.success(),
            "SSH fixture failed: {} {} daemon: {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr),
            fs::read_to_string(root.join("sshd.log"))?
        );
        Ok(())
    }
    .await;
    let _ = daemon.kill().await;
    let _ = daemon.wait().await;
    result
}
