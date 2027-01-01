use super::*;
use std::{
    fs,
    process::{Child, Command, Stdio},
};

struct Fixture {
    _root: tempfile::TempDir,
    profiles: ClientProfiles,
    app: CodexDesktopApplication,
    child: Child,
}
impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("home");
        fs::create_dir(&home)?;
        let image = root.path().join("Codex.exe");
        fs::create_dir(root.path().join("resources"))?;
        let source = PathBuf::from(std::env::var_os("SystemRoot").context("Windows root missing")?)
            .join("System32/sort.exe");
        fs::copy(&source, &image)?;
        fs::copy(&source, root.path().join("resources/codex.exe"))?;
        fs::write(root.path().join("resources/app.asar"), b"fixture")?;
        fs::write(home.join("config.toml"), b"# original")?;
        let directory = bridge_storage::Directory::open(root.path().join("profile"))?;
        directory.update_client_applications(|choices| {
            choices.codex = Some(image.clone());
            Ok(())
        })?;
        let profiles = ClientProfiles {
            directory,
            legacy: None,
            default_home: home.clone(),
            wsl_supported: false,
        };
        let app = CodexDesktopApplication::open(&image)?;
        let child = Command::new(image)
            .env("CODEX_HOME", &home)
            .env("CODEX_SQLITE_HOME", &home)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            _root: root,
            profiles,
            app,
            child,
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

#[tokio::test]
async fn submitted_quit_requires_complete_exit_and_unknown_results_block_other_attempts()
-> Result<()> {
    tokio::task::spawn_blocking(|| {
        for unknown in [true, false] {
            let mut fixture = Fixture::new()?;
            let receipts = Journal::open(&fixture.profiles.directory)?;
            let reviews = Arc::new(Mutex::new(Confirmations::default()));
            let consumer = std::env::current_exe()?;
            let initialization = Initialization {
                profiles: &fixture.profiles,
                receipts: &receipts,
                operation: Uuid::new_v4(),
                application: &fixture.app,
                consumer: &consumer,
                component: &consumer,
                component_digest: "fixture",
            };
            let review = prepare_or_quit(&initialization, None, &reviews, || Ok(()))?
                .context("review missing")?;
            let token = Uuid::parse_str(review["token"].as_str().unwrap())?;
            let mut dispatches = 0;
            let result = prepare_or_quit_with(
                &initialization,
                Some(token),
                &reviews,
                || Ok(()),
                Duration::ZERO,
                |process, before| {
                    assert_eq!(process.pid, fixture.child.id());
                    before().expect("the final audit must persist a receipt before dispatch");
                    assert!(
                        bridge_platform::check_codex_desktop_quit(&fixture.profiles.default_home)
                            .is_err()
                    );
                    dispatches += 1;
                    if !unknown {
                        drop(fixture.child.stdin.take());
                        assert!(fixture.child.wait().unwrap().success());
                    }
                    CodexQuitOutcome::OutcomeUnknown {
                        reason: "synthetic single dispatch".into(),
                    }
                },
            );
            assert_eq!(dispatches, 1);
            assert!(
                fixture
                    .profiles
                    .default_home
                    .join("bridge-desktop-runtime/records/normal-quit.json")
                    .is_file()
            );
            assert!(
                !fixture
                    .profiles
                    .default_home
                    .join("bridge-rust-hosted")
                    .exists()
            );
            if unknown {
                assert!(result.is_err());
                assert!(fixture.child.try_wait()?.is_none());
                assert!(prepare_or_quit(&initialization, None, &reviews, || Ok(())).is_err());
                assert!(CodexDesktopLifecycle::acquire(&fixture.profiles.default_home).is_err());
            } else {
                assert!(result?.is_none());
                CodexDesktopLifecycle::acquire(&fixture.profiles.default_home)?.check()?;
            }
            assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[tokio::test]
async fn unavailable_inventory_requires_one_bound_confirmation_and_never_replays_it() -> Result<()>
{
    tokio::task::spawn_blocking(|| {
        let mut fixture = Fixture::new()?;
        let receipts = Journal::open(&fixture.profiles.directory)?;
        let reviews = Arc::new(Mutex::new(Confirmations::default()));
        let operation = Uuid::new_v4();
        let consumer = std::env::current_exe()?;
        let initialization = Initialization {
            profiles: &fixture.profiles,
            receipts: &receipts,
            operation,
            application: &fixture.app,
            consumer: &consumer,
            component: &consumer,
            component_digest: "fixture",
        };
        let prepare = || -> Result<Uuid> {
            let value = prepare_or_quit(&initialization, None, &reviews, || Ok(()))?
                .context("confirmation missing")?;
            ensure!(value["requestId"] == operation.to_string());
            Ok(Uuid::parse_str(
                value["token"].as_str().context("token missing")?,
            )?)
        };
        let token = prepare()?;
        let mut runtime = json!({"localDesktop":true,"canManage":true});
        reviews.lock().unwrap().project(&mut runtime);
        assert_eq!(
            runtime["initializationConfirmation"]["token"],
            token.to_string()
        );
        assert!(
            reviews
                .lock()
                .unwrap()
                .cancel(Uuid::new_v4(), token)
                .is_err()
        );
        reviews.lock().unwrap().cancel(operation, token)?;
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        let token = prepare()?;
        assert!(fixture.child.try_wait()?.is_none());
        assert!(
            !fixture
                .profiles
                .default_home
                .join("bridge-rust-hosted")
                .exists()
        );
        assert!(!receipts.has_pending_codex_writes()?);
        assert!(
            prepare_or_quit(&initialization, Some(Uuid::new_v4()), &reviews, || Ok(())).is_err()
        );
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        let token = prepare()?;
        fs::write(
            fixture.profiles.default_home.join("config.toml"),
            b"# changed",
        )?;
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        fs::write(
            fixture.profiles.default_home.join("config.toml"),
            b"# original",
        )?;
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        let token = prepare()?;
        assert!(
            prepare_or_quit(&initialization, Some(token), &reviews, || anyhow::bail!(
                "known busy"
            ))
            .is_err()
        );
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        let token = prepare()?;
        reviews.lock().unwrap().0.as_mut().unwrap().expires =
            StdInstant::now() - Duration::from_secs(1);
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        let token = prepare()?;
        // The synthetic sort App has no eligible UIA window. Its definitive
        // pre-dispatch failure consumes the proof and cannot create a receipt.
        let error = prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).unwrap_err();
        assert!(error.to_string().contains("尚未提交正常退出"), "{error:#}");
        assert!(
            !fixture
                .profiles
                .default_home
                .join("bridge-desktop-runtime/records/normal-quit.json")
                .exists()
        );
        assert!(prepare_or_quit(&initialization, Some(token), &reviews, || Ok(())).is_err());
        receipts.reserve_codex_launch(Uuid::new_v4(), [1; 32], [2; 32])?;
        assert!(prepare_or_quit(&initialization, None, &reviews, || Ok(())).is_err());
        assert!(reviews.lock().unwrap().0.is_none());
        Ok::<_, anyhow::Error>(())
    })
    .await?
}
