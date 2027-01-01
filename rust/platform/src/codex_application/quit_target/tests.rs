use super::*;
use crate::CodexDesktopLifecycle;
use std::{
    env, fs,
    io::Write,
    time::{Duration, Instant},
};

#[test]
fn exact_app_and_its_writer_share_a_persistent_single_dispatch_receipt() -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let system =
        PathBuf::from(env::var_os("SystemRoot").context("Windows root missing")?).join("System32");
    let executable = root.path().join("Codex.exe");
    let native = root.path().join("resources/codex.exe");
    fs::create_dir(native.parent().unwrap())?;
    fs::copy(system.join("cmd.exe"), &executable)?;
    fs::copy(system.join("cmd.exe"), &native)?;
    fs::write(root.path().join("resources/app.asar"), b"fixture")?;
    let application = CodexDesktopApplication::open(&executable)?;
    let mut child = Command::new(&executable)
        .current_dir(root.path())
        .args(["/d", "/c", r"resources\codex.exe", "/d", "/q"])
        .env("CODEX_HOME", &home)
        .env("CODEX_SQLITE_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| {
        // Both processes must finish startup before we inspect their launch environments.
        let ready = root.path().join("writer.ready");
        child
            .stdin
            .as_mut()
            .context("synthetic writer stdin")?
            .write_all(b"echo ready>writer.ready\r\n")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.try_exists()? {
            ensure!(child.try_wait()?.is_none(), "synthetic writer exited early");
            ensure!(Instant::now() < deadline, "synthetic writer did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        let target = application.quit_target(&home)?.context("synthetic App")?;
        assert_eq!(target.processes.len(), 2);
        assert_eq!(target.main_process().pid, child.id());
        assert_eq!(application.quit_target(&home)?.as_ref(), Some(&target));
        assert!(!target.exited()?);
        let other = tempfile::tempdir()?;
        assert!(application.quit_target(other.path()).is_err());
        let wrong_lifecycle = CodexDesktopLifecycle::acquire(other.path())?;
        assert!(wrong_lifecycle.submit_quit(&target).is_err());
        drop(wrong_lifecycle);
        let lifecycle = CodexDesktopLifecycle::acquire(&home)?;
        let first = lifecycle.submit_quit(&target).context("first submit")?;
        assert!(lifecycle.check().is_err());
        assert!(lifecycle.submit_quit(&target).is_err());
        assert!(lifecycle.withdraw_unsubmitted_quit(b"foreign").is_err());
        lifecycle.withdraw_unsubmitted_quit(&first)?;
        lifecycle.check()?;
        let submitted = lifecycle.submit_quit(&target).context("second submit")?;
        drop(lifecycle);
        assert!(crate::check_codex_desktop_quit(&home).is_err());
        assert!(CodexDesktopLifecycle::acquire(&home).is_err());
        drop(child.stdin.take());
        assert!(child.wait()?.success());
        assert!(target.exited()?);
        assert!(application.completely_stopped()?);
        CodexDesktopLifecycle::acquire(&home)?.check()?;
        assert_eq!(
            fs::read(home.join("bridge-desktop-runtime/records/normal-quit.json"))?,
            submitted
        );
        Ok(())
    })();
    drop(child.stdin.take());
    if child.try_wait()?.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}

#[test]
fn parent_cycles_or_reused_parent_generations_cannot_own_a_writer() {
    let member = |pid, parent, created| HostedProcess {
        process: crate::ProcessSnapshot {
            pid,
            creation_time_100ns: created,
            image_path: "Codex.exe".into(),
            user_sid: "synthetic".into(),
        },
        parent_pid: parent,
    };
    let main = member(10, 1, 5);
    assert!(related(
        10,
        &[main.clone(), member(11, 10, 6), member(12, 11, 7)]
    ));
    assert!(!related(10, &[main.clone(), member(11, 99, 6)]));
    assert!(!related(
        10,
        &[main.clone(), member(11, 12, 6), member(12, 11, 6)]
    ));
    assert!(!related(10, &[main, member(11, 10, 4)]));
}
