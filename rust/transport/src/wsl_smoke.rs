use super::*;
use std::{env, fs, time::Duration};
use tokio::time::timeout;

async fn isolated_helper(remote: &Remote, distribution: &str) -> Result<Command> {
    let list = Command::new("wsl.exe")
        .args(["--list", "--running", "--quiet"])
        .kill_on_drop(true)
        .output()
        .await?;
    ensure!(list.status.success() && distribution.is_ascii());
    let running = String::from_utf8(list.stdout)?.replace('\0', "");
    ensure!(running.lines().any(|line| line.trim() == distribution));
    let production = remote.wsl_process()?;
    let mut arguments = production.as_std().get_args();
    let mut command = Command::new(production.as_std().get_program());
    command
        .args(arguments.by_ref().take(5))
        .args([
            "/bin/sh",
            "-c",
            r#"set -eu
fixture=$(mktemp -d /tmp/bridge-wsl-smoke.XXXXXXXX)
case "$fixture" in /tmp/bridge-wsl-smoke.????????) ;; *) exit 1 ;; esac
trap 'rm -rf -- "$fixture"' EXIT
/usr/bin/env -i HOME="$fixture" PATH=/usr/bin:/bin "$@""#,
            "isolated-wsl-test",
        ])
        .args(arguments);
    Ok(command)
}

#[tokio::test]
#[ignore = "requires an explicitly selected running WSL distribution and a packaged Linux helper"]
async fn packaged_helper_handshakes_and_rejects_changed_mounted_bytes() -> Result<()> {
    let distribution = env::var("CMB_TEST_WSL_DISTRO")?;
    let user = env::var("CMB_TEST_WSL_USER")?;
    let source = PathBuf::from(env::var_os("CMB_TEST_WSL_HELPER").context("missing helper")?);
    let fixture = tempfile::tempdir()?;
    let package = fixture.path().join("Bridge 测试");
    let resource = package.join("resources/remote/bridge-remote-linux-x64");
    fs::create_dir_all(&resource)?;
    for name in ["bridge-remote", "bridge-remote.manifest.json"] {
        fs::copy(source.join(name), resource.join(name))?;
    }
    let artifact = HelperArtifact::for_package(&package.join("Codex Mobile Bridge.exe"))?;
    let codex_home = fixture.path().join("empty codex home");
    fs::create_dir(&codex_home)?;
    let remote = Remote::wsl(
        &distribution,
        &user,
        &windows_path_to_wsl(&codex_home.canonicalize()?)?,
        artifact.executable(),
        artifact.version(),
        artifact.digest(),
    )?;
    let run = || async {
        let mut command = isolated_helper(&remote, &distribution).await?;
        remote
            .exchange_with_helper(&mut command, Query::Hello)
            .await
    };
    let deadline = Duration::from_secs(20);
    let hello = timeout(deadline, run()).await??;
    remote.validate_hello(&hello)?;
    let mut bytes = fs::read(artifact.executable())?;
    *bytes.last_mut().context("empty helper")? ^= 1;
    fs::write(artifact.executable(), bytes)?;
    let mut changed = isolated_helper(&remote, &distribution).await?;
    let output = timeout(deadline, changed.output()).await??;
    ensure!(!output.status.success() && output.stdout.is_empty());
    ensure!(fs::read_dir(codex_home)?.next().is_none());
    Ok(())
}
