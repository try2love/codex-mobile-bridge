use super::*;
mod native;
use std::{
    cell::{Cell, RefCell},
    fs,
};

#[derive(Clone, Copy, Default)]
enum Failure {
    #[default]
    None,
    Before,
    After,
}
#[derive(Default)]
struct TestEnvironment {
    value: RefCell<Option<CodexLaunchValue>>,
    failure: Cell<Failure>,
    writes: Cell<usize>,
    read_error: Cell<bool>,
}
impl Environment for TestEnvironment {
    fn capture(&self) -> Result<Option<CodexLaunchValue>> {
        ensure!(
            !self.read_error.get(),
            "injected unverified environment value"
        );
        Ok(self.value.borrow().clone())
    }
    fn replace(
        &self,
        expected: Option<&CodexLaunchValue>,
        replacement: Option<&CodexLaunchValue>,
    ) -> Result<()> {
        ensure!(self.value.borrow().as_ref() == expected, CHANGED);
        let failure = self.failure.replace(Failure::None);
        ensure!(
            !matches!(failure, Failure::Before),
            "injected failure before registry write"
        );
        *self.value.borrow_mut() = replacement.cloned();
        self.writes.set(self.writes.get() + 1);
        ensure!(
            !matches!(failure, Failure::After),
            "injected uncertain registry write"
        );
        Ok(())
    }
}

struct Fixture {
    root: tempfile::TempDir,
    files: HostedFiles,
    source: PathBuf,
    _serial: std::sync::MutexGuard<'static, ()>,
}
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
impl Fixture {
    fn new() -> Result<Self> {
        // Production intentionally rejects concurrent user registration. Keep
        // the independent fake-environment fixtures from contending for it.
        let serial = SERIAL.lock().unwrap();
        let root = tempfile::tempdir()?;
        let home = root.path().join(".codex");
        fs::create_dir(&home)?;
        let source = root.path().join("source.exe");
        fs::write(&source, b"MZ isolated component bytes 1")?;
        prepare_ordinary(&home, &source, &source, &source, &source)?;
        let files = HostedFiles::open(&home, false)?.context(INVALID)?;
        Ok(Self {
            root,
            files,
            source,
            _serial: serial,
        })
    }
    fn upgrade(&self) -> Result<()> {
        fs::write(&self.source, b"MZ isolated component bytes 2")?;
        prepare_ordinary(
            &self.root.path().join(".codex"),
            &self.source,
            &self.source,
            &self.source,
            &self.source,
        )?;
        Ok(())
    }
    fn enabled(&self) -> Result<bool> {
        control_enabled(&self.files, &settings(&self.files)?)
    }
}

#[test]
fn preparing_restart_retires_only_a_fully_stopped_generation() -> Result<()> {
    let f = Fixture::new()?;
    let home = f.root.path().join(".codex");
    let current = bridge_platform::inspect_hosted_process(std::process::id())?;
    let mut stopped = current.clone();
    stopped.process.creation_time_100ns -= 1;
    let mut record = serde_json::json!({
        "protocol": PROTOCOL,
        "settings": settings(&f.files)?,
        "identity": {
            "generation": uuid::Uuid::new_v4(),
            "nativePid": current.process.pid,
            "home": home,
            "version": "0.180.0",
            "serverInfo": {}
        },
        "processes": {"app": stopped, "host": stopped, "adapter": stopped, "native": stopped},
        "endpoint": bridge_platform::hosted_pipe_name(),
        "token": "a".repeat(64)
    });
    let prepare = |source: &Path| prepare_ordinary(&home, &f.source, &f.source, source, &f.source);
    for member in ["app", "host", "adapter", "native"] {
        record["processes"][member] = serde_json::to_value(&current)?;
        let bytes = serde_json::to_vec(&record)?;
        let old = f.files.read(HostedRecord::Active)?;
        f.files
            .replace(HostedRecord::Active, old.as_deref(), &bytes)?;
        assert!(prepare(&f.source).is_err(), "live {member} admitted");
        assert_eq!(
            f.files.read(HostedRecord::Active)?.as_deref(),
            Some(bytes.as_slice())
        );
        record["processes"][member] = serde_json::to_value(&stopped)?;
    }
    let bytes = serde_json::to_vec(&record)?;
    let old = f.files.read(HostedRecord::Active)?;
    f.files
        .replace(HostedRecord::Active, old.as_deref(), &bytes)?;
    assert!(prepare(&f.root.path().join("missing.exe")).is_err());
    assert_eq!(
        f.files.read(HostedRecord::Active)?.as_deref(),
        Some(bytes.as_slice())
    );
    prepare(&f.source)?;
    assert!(f.files.read(HostedRecord::Active)?.is_none());
    f.files.replace(HostedRecord::Active, None, b"{}")?;
    assert!(prepare(&f.source).is_err());
    assert_eq!(
        f.files.read(HostedRecord::Active)?.as_deref(),
        Some(b"{}".as_slice())
    );
    Ok(())
}

#[test]
fn reenabling_never_uses_the_previous_desktop_or_another_native_binary() -> Result<()> {
    let f = Fixture::new()?;
    let home = f.root.path().join(".codex");
    verify_ordinary_selection(&home, &f.source, &f.source)?;
    let other = f.root.path().join("other.exe");
    fs::copy(&f.source, &other)?;
    assert!(verify_ordinary_selection(&home, &other, &f.source).is_err());
    assert!(verify_ordinary_selection(&home, &f.source, &other).is_err());
    assert!(f.files.read(HostedRecord::Launch)?.is_none());
    Ok(())
}

#[test]
fn duplicate_registration_and_conditional_release_keep_the_original_environment() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    enable(&f.files, &environment, None)?;
    assert!(f.enabled()?);
    enable(&f.files, &environment, None)?;
    assert_eq!(environment.writes.get(), 1);
    disable(&f.files, &environment)?;
    assert!(!f.enabled()?);
    assert_eq!(environment.capture()?, None);
    disable(&f.files, &environment)?;
    assert_eq!(environment.writes.get(), 2);
    enable(&f.files, &environment, None)?;
    assert!(f.enabled()?);
    Ok(())
}

#[test]
fn uncertain_commit_is_reconciled_without_replaying_the_environment_write() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    environment.failure.set(Failure::After);
    assert!(enable(&f.files, &environment, None).is_err());
    assert!(!f.enabled()?);
    assert!(matches!(
        registration(&f.files)?.unwrap().phase,
        Phase::Enabling
    ));
    enable(&f.files, &environment, None)?;
    assert!(f.enabled()?);
    assert_eq!(environment.writes.get(), 1);
    Ok(())
}

#[test]
fn unowned_foreign_values_are_never_covered_or_restored_as_our_own() -> Result<()> {
    let f = Fixture::new()?;
    let foreign = CodexLaunchValue::for_path(Path::new(r"C:\another-app\cli.exe"))?;
    let environment = TestEnvironment::default();
    *environment.value.borrow_mut() = Some(foreign.clone());
    assert!(enable(&f.files, &environment, None).is_err());
    assert!(f.files.read(HostedRecord::Launch)?.is_none());
    disable(&f.files, &environment)?;
    assert!(!f.enabled()?);
    assert_eq!(environment.capture()?, Some(foreign));
    assert!(enable(&f.files, &environment, None).is_err());
    assert_eq!(environment.writes.get(), 0);
    *environment.value.borrow_mut() = None;
    enable(&f.files, &environment, None)?;
    disable(&f.files, &environment)?;
    assert_eq!(environment.capture()?, None);
    Ok(())
}

#[test]
fn external_changes_after_registration_survive_release_and_retry() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    enable(&f.files, &environment, None)?;
    let foreign = CodexLaunchValue::for_path(Path::new(r"C:\other\native.exe"))?;
    *environment.value.borrow_mut() = Some(foreign.clone());
    disable(&f.files, &environment)?;
    assert!(!f.enabled()?);
    assert_eq!(environment.capture()?, Some(foreign));
    assert!(enable(&f.files, &environment, None).is_err());
    assert_eq!(environment.writes.get(), 1);
    Ok(())
}

#[test]
fn interrupted_component_upgrade_retains_prior_ownership_until_release() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    enable(&f.files, &environment, None)?;
    let old = environment.capture()?;
    f.upgrade()?;
    for _ in 0..2 {
        environment.failure.set(Failure::Before);
        assert!(enable(&f.files, &environment, None).is_err());
        assert_eq!(environment.capture()?, old);
    }
    disable(&f.files, &environment)?;
    assert_eq!(environment.capture()?, None);
    assert_eq!(environment.writes.get(), 2);
    Ok(())
}

#[test]
fn uncertain_release_revokes_control_and_does_not_repeat_restoration() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    enable(&f.files, &environment, None)?;
    environment.failure.set(Failure::After);
    assert!(disable(&f.files, &environment).is_err());
    assert!(!f.enabled()?);
    assert!(enable(&f.files, &environment, None).is_err());
    disable(&f.files, &environment)?;
    assert_eq!(environment.writes.get(), 2);
    assert_eq!(environment.capture()?, None);
    Ok(())
}

#[test]
fn component_changes_and_foreign_inherited_overrides_fail_before_registration() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    assert!(enable(&f.files, &environment, Some(f.source.as_os_str())).is_err());
    let adapter = settings(&f.files)?.adapter;
    fs::write(&adapter, b"MZ changed bytes")?;
    assert!(enable(&f.files, &environment, None).is_err());
    assert_eq!(environment.writes.get(), 0);
    assert!(f.files.read(HostedRecord::Launch)?.is_none());
    Ok(())
}

#[test]
fn unreadable_foreign_environment_revokes_local_control_without_restoring_it() -> Result<()> {
    let f = Fixture::new()?;
    let environment = TestEnvironment::default();
    enable(&f.files, &environment, None)?;
    environment.read_error.set(true);
    let status = launch_status(&f.files, &environment)?;
    assert!(status.configured && status.can_release && !status.registered);
    assert!(disable(&f.files, &environment).is_err());
    assert!(!f.enabled()?);
    assert!(launch_status(&f.files, &environment)?.disabled);
    environment.read_error.set(false);
    let foreign = CodexLaunchValue::for_path(Path::new(r"C:\external\codex.exe"))?;
    *environment.value.borrow_mut() = Some(foreign.clone());
    disable(&f.files, &environment)?;
    assert_eq!(environment.capture()?, Some(foreign));
    assert_eq!(environment.writes.get(), 1);
    Ok(())
}
