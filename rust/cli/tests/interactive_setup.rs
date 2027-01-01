#![cfg(target_os = "linux")]

use anyhow::{Context, Result, ensure};
use bridge_storage::{Directory, Profile};
use std::{
    io::{Read, Write},
    net::TcpStream,
    os::unix::fs::MetadataExt,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

fn wait_for(
    child: &mut Child,
    output: &mut Vec<u8>,
    chunks: &Receiver<Vec<u8>>,
    text: &str,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !plain_text(output).contains(text) {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!(
                "CLI exited before rendering {text:?}: {status}\n{}",
                plain_text(output)
            );
        }
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for {text:?}\n{}",
            plain_text(output)
        );
        if let Ok(chunk) = chunks.recv_timeout(Duration::from_millis(100)) {
            output.extend_from_slice(&chunk);
        }
    }
    Ok(())
}

fn plain_text(bytes: &[u8]) -> String {
    // A PTY read may split a multi-byte label or an ANSI escape sequence.
    let value = String::from_utf8_lossy(bytes);
    let mut result = String::new();
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for sequence_character in chars.by_ref() {
                if ('@'..='~').contains(&sequence_character) {
                    break;
                }
            }
        } else {
            result.push(character);
        }
    }
    result
}

fn type_bytes(stdin: &mut ChildStdin, bytes: &[u8]) -> Result<()> {
    for byte in bytes {
        stdin.write_all(&[*byte])?;
        stdin.flush()?;
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn launch_console(
    temp: &tempfile::TempDir,
    data_home: &std::path::Path,
) -> Result<(Child, ChildStdin, Receiver<Vec<u8>>)> {
    launch_binary(
        temp,
        data_home,
        std::path::Path::new(env!("CARGO_BIN_EXE_bridge-cli")),
    )
}

fn launch_binary(
    temp: &tempfile::TempDir,
    data_home: &std::path::Path,
    binary: &std::path::Path,
) -> Result<(Child, ChildStdin, Receiver<Vec<u8>>)> {
    // The shell keeps its PID across exec. util-linux script is only the PTY parent.
    let command = r#"stty cols 120 rows 40 && echo "$$" > "$HOME/console.pid" && exec "$TEST_CLI""#;
    let mut child = Command::new("script")
        .args(["-q", "-e", "-f", "-c", command, "/dev/null"])
        .env("TEST_CLI", binary)
        .env(
            "PATH",
            std::env::join_paths([temp.path().join("bin"), "/usr/bin".into(), "/bin".into()])?,
        )
        .env("HOME", temp.path())
        .env("XDG_DATA_HOME", data_home)
        .env("CODEX_HOME", temp.path().join("codex"))
        .env("TERM", "xterm-256color")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("start CLI in a pseudo-terminal")?;
    let stdin = child.stdin.take().context("CLI stdin missing")?;
    let stdout = child.stdout.take().context("CLI stdout missing")?;
    let (sender, chunks) = mpsc::channel();
    thread::spawn(move || {
        let mut stdout = stdout;
        let mut buffer = [0; 4096];
        while let Ok(length) = stdout.read(&mut buffer) {
            if length == 0 {
                break;
            }
            if sender.send(buffer[..length].to_vec()).is_err() {
                break;
            }
        }
    });
    Ok((child, stdin, chunks))
}

fn wait_child(child: &mut Child) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "CLI exited unsuccessfully: {status}");
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "CLI did not exit");
        thread::sleep(Duration::from_millis(50));
    }
}

fn read_service_status(profile: &std::path::Path) -> Result<(Uuid, u32, String)> {
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile.join("cli-service.json"))?)?;
    Ok((
        serde_json::from_value(value["status"]["instanceId"].clone())?,
        value["status"]["pid"]
            .as_u64()
            .context("service pid missing")? as u32,
        value["status"]["urls"][0]
            .as_str()
            .context("service URL missing")?
            .to_owned(),
    ))
}

fn wait_for_listener(url: &str, available: bool) -> Result<()> {
    let address = url.strip_prefix("http://").context("invalid service URL")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let connected = TcpStream::connect(address).is_ok();
        if connected == available {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "listener state did not become {available}"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn stop_isolated_service(profile: &std::path::Path) -> Result<()> {
    stop_isolated_binary(
        profile,
        std::path::Path::new(env!("CARGO_BIN_EXE_bridge-cli")),
    )
}

fn stop_isolated_binary(profile: &std::path::Path, binary: &std::path::Path) -> Result<()> {
    let Ok((_, pid, _)) = read_service_status(profile) else {
        return Ok(());
    };
    let process_executable = std::fs::metadata(format!("/proc/{pid}/exe"))?;
    let bridge_cli = std::fs::metadata(binary)?;
    if (process_executable.dev(), process_executable.ino()) == (bridge_cli.dev(), bridge_cli.ino())
        && let Some(pid) = rustix::process::Pid::from_raw(pid as i32)
        && let Ok(pidfd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
    {
        let _ = rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::TERM);
    }
    Ok(())
}

#[test]
fn ssh_console_rechecks_confirmation_and_never_reports_success_without_hello() -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::{fs, os::unix::fs::PermissionsExt};

    let temp = tempfile::tempdir()?;
    let codex = temp.path().join("codex");
    fs::create_dir(&codex)?;
    let db = rusqlite::Connection::open(codex.join(".codex-global-state.sqlite"))?;
    db.execute_batch(
        "CREATE TABLE settings(scope TEXT, key TEXT, value TEXT, PRIMARY KEY(scope,key))",
    )?;
    let register = |alias: &str| {
        let hosts = serde_json::json!([
            {"hostId":"host-1","alias":alias,"displayName":"Demo\u{202e}host"}
        ]);
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES('global', 'codex-managed-remote-connections', ?1)",
            [hosts.to_string()],
        )
    };
    register("fake-host")?;
    let data = temp.path().join("data");
    let profile = data.join("bridge-cli-preview");
    Directory::open(&profile)?.save(&Profile::new(codex.clone(), 0, "a-long-test-password")?)?;

    let bin = temp.path().join("bin");
    let target = bridge_transport::HelperTarget::packaged()?;
    let resources = bin.join("resources/remote").join(target.resource_name());
    fs::create_dir_all(&resources)?;
    let binary = bin.join("bridge-cli");
    fs::copy(env!("CARGO_BIN_EXE_bridge-cli"), &binary)?;
    let payload = b"#!/bin/sh\nexit 1\n";
    let version = env!("CARGO_PKG_VERSION");
    let digest = format!("{:x}", Sha256::digest(payload));
    let helper = resources.join("bridge-remote");
    fs::write(&helper, payload)?;
    fs::write(
        resources.join("bridge-remote.manifest.json"),
        serde_json::json!({
            "formatVersion":1,"version":version,"platform":target.platform(),
            "architecture":target.architecture(),"executable":"bridge-remote",
            "sha256":digest,"size":payload.len()
        })
        .to_string(),
    )?;

    // Run the real remote installer against a private HOME, without any network.
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        r#"#!/bin/sh
set -eu
while [ "$1" != -- ]; do shift; done
echo "$2" >> "$HOME/calls"
[ "$#" = 3 ] && [ "$2" = fake-host ] || exit 1
case "$3" in
  'exec /bin/sh -c '*bridge-helper-install*|test*BRIDGE_HELPER_CACHE*) exec /bin/sh -c "$3";;
  *) exit 1;;
esac
"#,
    )?;
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700))?;
    let calls = temp.path().join("calls");
    let installed = temp.path().join(format!(
        ".cache/codex-mobile-bridge/{version}-{digest}/bridge-remote"
    ));
    let (mut child, mut stdin, chunks) = launch_binary(&temp, &data, &binary)?;
    let result = (|| {
        let mut press = |keys: &[u8], expected: &str| -> Result<()> {
            type_bytes(&mut stdin, keys)?;
            wait_for(&mut child, &mut Vec::new(), &chunks, expected)
        };
        press(b"", "网关运行中")?;
        press(b"h", r"Demo\u{202E}host")?;
        press(b"\r", &digest)?;
        press(b"n", "已取消部署")?;
        press(b"\r", &digest)?;
        register("other-host")?;
        press(b"y", "主机已变化")?;
        register("fake-host")?;
        press(b"\r", &digest)?;
        fs::write(&helper, b"changed helper")?;
        press(b"y", "助手资源已变化")?;
        fs::write(&helper, payload)?;
        ensure!(!calls.exists(), "unconfirmed target reached SSH");
        press(b"\r", &digest)?;
        // The script installs correctly but cannot answer Hello. A duplicate Y
        // must not start a second upload, including after the failure.
        press(b"yy", "未确认部署结果")?;
        ensure!(fs::read(&installed)? == payload);
        ensure!(fs::read_to_string(calls)? == "fake-host\nfake-host\n");
        press(b"\x1b", "网关运行中")?;
        press(b"s", "停止后台网关")?;
        press(b"y", "网关已停止")?;
        type_bytes(&mut stdin, b"q")?;
        wait_child(&mut child)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stop_isolated_binary(&profile, &binary);
    }
    result
}

#[test]
fn interactive_setup_returns_to_invalid_field_then_stops_only_after_confirmation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let codex = temp.path().join("codex");
    std::fs::create_dir(&codex)?;
    let data_home = temp.path().join("data");
    let profile_root = data_home.join("bridge-cli-preview");
    let (mut child, mut stdin, chunks) = launch_console(&temp, &data_home)?;
    let mut output = Vec::new();
    let result = (|| {
        wait_for(&mut child, &mut output, &chunks, "Linux Console")?;
        type_bytes(&mut stdin, b"\r")?;
        type_bytes(
            &mut stdin,
            b"\x7f\x7f\x7f\x7f0\rnot-an-ip\rpassword-long-enough\rpassword-long-enough\r",
        )?;
        wait_for(&mut child, &mut output, &chunks, "invalidIPv4addresssyntax")?;
        type_bytes(
            &mut stdin,
            b"\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\r\r\r",
        )?;
        // First run derives the password hash and commits the profile before
        // the service startup clock begins. Check both phases independently.
        let directory = Directory::open(&profile_root)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !directory.configured() {
            ensure!(
                child.try_wait()?.is_none(),
                "CLI exited before saving setup"
            );
            ensure!(Instant::now() < deadline, "first-run profile was not saved");
            thread::sleep(Duration::from_millis(50));
        }
        let profile = directory.read()?;
        ensure!(profile.port == 0, "CLI did not save the corrected port");
        ensure!(profile.codex_home == codex, "CLI changed the Codex home");
        ensure!(!profile.lan, "cleared LAN address still enabled LAN access");
        wait_for(&mut child, &mut output, &chunks, "网关运行中")?;
        let (_, _, url) = read_service_status(&profile_root)?;
        wait_for_listener(&url, true)?;
        type_bytes(&mut stdin, b"c")?;
        wait_for(&mut child, &mut output, &chunks, "云账号网页访问")?;
        type_bytes(&mut stdin, b"a")?;
        wait_for(&mut child, &mut output, &chunks, "账号服务")?;
        type_bytes(&mut stdin, b"https://example.invalid\rtest\rqrsnc")?;
        wait_for(&mut child, &mut output, &chunks, "•••••")?;
        ensure!(!plain_text(&output).contains("qrsnc"));
        type_bytes(&mut stdin, b"\x1b\x1b")?;
        ensure!(!profile_root.join("cloud-web.json").exists());
        type_bytes(&mut stdin, b"S")?;
        wait_for(
            &mut child,
            &mut output,
            &chunks,
            "停止后台网关并断开手机访问？",
        )?;
        wait_for_listener(&url, true)?;
        type_bytes(&mut stdin, b"y")?;
        wait_for(&mut child, &mut output, &chunks, "网关已停止")?;
        wait_for_listener(&url, false)?;
        type_bytes(&mut stdin, b"q")?;
        wait_child(&mut child)?;
        let _lock = directory.lock()?;
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stop_isolated_service(&profile_root);
    }
    result
}

#[test]
fn cli_service_survives_console_exit_and_stops_from_a_later_console() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let codex = temp.path().join("codex");
    std::fs::create_dir(&codex)?;
    let data_home = temp.path().join("data");
    let profile_root = data_home.join("bridge-cli-preview");
    let directory = Directory::open(&profile_root)?;
    directory.save(&Profile::new(codex, 0, "a-long-test-password")?)?;
    let result = (|| {
        let (mut first, mut first_stdin, first_chunks) = launch_console(&temp, &data_home)?;
        let mut output = Vec::new();
        wait_for(&mut first, &mut output, &first_chunks, "网关运行中")?;
        let (instance, pid, url) = read_service_status(&profile_root)?;
        ensure!(
            pid != first.id(),
            "detached Gateway must use its own process"
        );
        ensure!(
            profile_root.join("cli-service.lock").is_file(),
            "service lock file missing"
        );
        wait_for_listener(&url, true)?;
        type_bytes(&mut first_stdin, b"q")?;
        wait_child(&mut first)?;
        ensure!(
            read_service_status(&profile_root)?.0 == instance,
            "service stopped with its console"
        );
        wait_for_listener(&url, true)?;

        let (mut second, mut second_stdin, second_chunks) = launch_console(&temp, &data_home)?;
        let mut second_output = Vec::new();
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "网关运行中",
        )?;
        let (second_instance, second_pid, _) = read_service_status(&profile_root)?;
        ensure!(
            second_instance == instance && second_pid == pid,
            "CLI failed to attach to existing service"
        );
        type_bytes(&mut second_stdin, b"S")?;
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "停止后台网关并断开手机访问？",
        )?;
        type_bytes(&mut second_stdin, b"y")?;
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "网关已停止",
        )?;
        wait_for_listener(&url, false)?;
        type_bytes(&mut second_stdin, b"q")?;
        wait_child(&mut second)?;
        ensure!(
            !profile_root.join("cli-service.json").exists(),
            "stopped service record was not removed"
        );
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        let _ = stop_isolated_service(&profile_root);
    }
    result
}

#[test]
fn cli_service_survives_ctrl_c_and_stops_from_a_later_console() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let codex = temp.path().join("codex");
    std::fs::create_dir(&codex)?;
    let data_home = temp.path().join("data");
    let profile_root = data_home.join("bridge-cli-preview");
    let directory = Directory::open(&profile_root)?;
    directory.save(&Profile::new(codex, 0, "a-long-test-password")?)?;
    let result = (|| {
        let (mut first, mut first_stdin, first_chunks) = launch_console(&temp, &data_home)?;
        let mut output = Vec::new();
        wait_for(&mut first, &mut output, &first_chunks, "网关运行中")?;
        let (instance, _, url) = read_service_status(&profile_root)?;
        wait_for_listener(&url, true)?;
        type_bytes(&mut first_stdin, b"\x03")?;
        wait_child(&mut first)?;
        ensure!(
            read_service_status(&profile_root)?.0 == instance,
            "Ctrl+C stopped the Gateway service"
        );
        wait_for_listener(&url, true)?;

        let (mut second, mut second_stdin, second_chunks) = launch_console(&temp, &data_home)?;
        let mut second_output = Vec::new();
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "网关运行中",
        )?;
        type_bytes(&mut second_stdin, b"S")?;
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "停止后台网关并断开手机访问？",
        )?;
        type_bytes(&mut second_stdin, b"y")?;
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "网关已停止",
        )?;
        wait_for_listener(&url, false)?;
        type_bytes(&mut second_stdin, b"q")?;
        wait_child(&mut second)?;
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        let _ = stop_isolated_service(&profile_root);
    }
    result
}

#[test]
fn cli_service_survives_terminal_hangup_and_stops_from_a_later_console() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let codex = temp.path().join("codex");
    std::fs::create_dir(&codex)?;
    let data_home = temp.path().join("data");
    let profile_root = data_home.join("bridge-cli-preview");
    let directory = Directory::open(&profile_root)?;
    directory.save(&Profile::new(codex, 0, "a-long-test-password")?)?;
    let mut first_console = None;
    let result = (|| {
        let (first, _first_stdin, first_chunks) = launch_console(&temp, &data_home)?;
        first_console = Some(first);
        let first = first_console
            .as_mut()
            .context("first CLI console is unavailable")?;
        let mut output = Vec::new();
        wait_for(first, &mut output, &first_chunks, "网关运行中")?;
        let (instance, _, url) = read_service_status(&profile_root)?;
        wait_for_listener(&url, true)?;

        let pid: i32 = std::fs::read_to_string(temp.path().join("console.pid"))?
            .trim()
            .parse()?;
        let console_pid =
            rustix::process::Pid::from_raw(pid).context("console process PID is invalid")?;
        let pidfd = rustix::process::pidfd_open(console_pid, rustix::process::PidfdFlags::empty())?;
        ensure!(
            std::fs::read_link(format!("/proc/{pid}/exe"))?
                == std::fs::canonicalize(env!("CARGO_BIN_EXE_bridge-cli"))?,
            "terminal process is not the test CLI"
        );
        rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::HUP)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if first.try_wait()?.is_some() {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "CLI did not exit after terminal hangup"
            );
            thread::sleep(Duration::from_millis(50));
        }
        ensure!(
            read_service_status(&profile_root)?.0 == instance,
            "terminal hangup stopped the Gateway service"
        );
        wait_for_listener(&url, true)?;

        let (mut second, mut second_stdin, second_chunks) = launch_console(&temp, &data_home)?;
        let mut second_output = Vec::new();
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "网关运行中",
        )?;
        type_bytes(&mut second_stdin, b"S")?;
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "停止后台网关并断开手机访问？",
        )?;
        type_bytes(&mut second_stdin, b"y")?;
        wait_for(
            &mut second,
            &mut second_output,
            &second_chunks,
            "网关已停止",
        )?;
        wait_for_listener(&url, false)?;
        type_bytes(&mut second_stdin, b"q")?;
        wait_child(&mut second)?;
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        if let Some(console) = first_console.as_mut() {
            let _ = console.kill();
            let _ = console.wait();
        }
        let _ = stop_isolated_service(&profile_root);
    }
    result
}
