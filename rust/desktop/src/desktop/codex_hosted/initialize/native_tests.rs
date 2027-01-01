//! Run explicitly, alone in a subprocess: the HKCU redirection is process-local.
use super::*;
use std::{cell::Cell, env, ffi::OsString, fs, os::windows::ffi::OsStrExt};
use windows_sys::Win32::System::LibraryLoader::{
    BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW,
    RegOpenCurrentUser, RegOverridePredefKey,
};

fn fixture_version(image: &Path) -> Result<()> {
    // A synthetic VERSIONINFO resource lets the fixture satisfy the same
    // installation validation as the real App, without weakening that check.
    let mut data = vec![0, 0, 52, 0, 0, 0];
    data.extend(
        "VS_VERSION_INFO\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    while data.len() % 4 != 0 {
        data.push(0);
    }
    data.extend(
        [
            0xfeef04bd_u32,
            0x00010000,
            0x00010000,
            0,
            0x00010000,
            0,
            0x3f,
            0,
            0x40004,
            1,
            0,
            0,
            0,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes),
    );
    let len = u16::try_from(data.len())?;
    data[..2].copy_from_slice(&len.to_le_bytes());
    let image = image
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let update = unsafe { BeginUpdateResourceW(image.as_ptr(), 0) };
    ensure!(!update.is_null(), "cannot prepare fixture VERSIONINFO");
    let changed = unsafe {
        UpdateResourceW(
            update,
            16usize as *const u16,
            std::ptr::without_provenance(1),
            0,
            data.as_ptr().cast(),
            data.len() as u32,
        )
    };
    let closed = unsafe { EndUpdateResourceW(update, i32::from(changed == 0)) };
    ensure!(
        changed != 0 && closed != 0,
        "cannot save fixture VERSIONINFO"
    );
    Ok(())
}

pub(in crate::desktop) struct Registry {
    user: HKEY,
    isolated: HKEY,
    name: Vec<u16>,
}
impl Registry {
    pub(in crate::desktop) fn isolated() -> Result<Self> {
        let name = OsString::from(format!(
            "Software\\CodexBridge-HostedFixture-{}",
            Uuid::new_v4()
        ))
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
        let mut user = std::ptr::null_mut();
        let mut isolated = std::ptr::null_mut();
        // Keep a real user handle: the predefined pseudo-handle is redirected.
        ensure!(unsafe { RegOpenCurrentUser(KEY_ALL_ACCESS, &mut user) } == 0);
        let create = unsafe {
            RegCreateKeyExW(
                user,
                name.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_ALL_ACCESS,
                std::ptr::null(),
                &mut isolated,
                std::ptr::null_mut(),
            )
        };
        if create != 0 {
            unsafe {
                RegCloseKey(user);
            }
            anyhow::bail!("cannot create isolated registry fixture: {create}");
        }
        let guard = Self {
            user,
            isolated,
            name,
        };
        ensure!(unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, isolated) } == 0);
        Ok(guard)
    }
}
impl Drop for Registry {
    fn drop(&mut self) {
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut());
            RegCloseKey(self.isolated);
            RegDeleteTreeW(self.user, self.name.as_ptr());
            RegCloseKey(self.user);
        }
    }
}

struct Fixture {
    profiles: ClientProfiles,
    home: PathBuf,
    application: CodexDesktopApplication,
    component: PathBuf,
    consumer: PathBuf,
    launches: Cell<usize>,
    _root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let install = root.path().join("install");
        fs::create_dir_all(install.join("resources"))?;
        let app = install.join("Codex.exe");
        fs::copy(
            env::var_os("CMB_TEST_HOSTED_LAUNCH_APP")
                .context("build hosted-app-native example first")?,
            &app,
        )?;
        fixture_version(&app)?;
        fs::copy(
            env::var_os("CMB_TEST_CODEX").context("current Codex CLI required")?,
            install.join("resources/codex.exe"),
        )?;
        fs::write(
            install.join("resources/app.asar"),
            b"isolated native fixture",
        )?;
        let home = root.path().join("codex");
        fs::create_dir(&home)?;
        fs::write(
            home.join("config.toml"),
            r#"cli_auth_credentials_store = "file"
model_provider = "bridge_api"
model = "fixture-model"
[model_providers.bridge_api]
name = "Isolated fixture"
base_url = "http://127.0.0.1:1/v1"
requires_openai_auth = true
wire_api = "responses"
"#,
        )?;
        fs::write(
            home.join("auth.json"),
            br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-hosted-key"}"#,
        )?;
        let directory = bridge_storage::Directory::open(root.path().join("profile"))?;
        directory.update_client_applications(|choices| {
            choices.codex = Some(app.clone());
            Ok(())
        })?;
        let profiles = ClientProfiles {
            directory,
            legacy: None,
            default_home: home.clone(),
            wsl_supported: false,
        };
        let application = CodexDesktopApplication::open(&app)?;
        // Cargo may rebuild its output while this fixture is checking UUID
        // reuse. Use one private component image for this fixture's lifetime.
        let component = root.path().join("bridge-codex-hosted.exe");
        fs::copy(
            env::var_os("CMB_TEST_HOSTED_ADAPTER").context("production adapter required")?,
            &component,
        )?;
        Ok(Self {
            _root: root,
            profiles,
            home,
            application,
            component,
            consumer: env::current_exe()?.canonicalize()?,
            launches: Cell::new(0),
        })
    }

    async fn initialize(&self, operation: Uuid) -> Result<()> {
        let receipts = Journal::open(&self.profiles.directory)?;
        let _profile = self.profiles.directory.lock()?;
        let digest = format!("{:x}", Sha256::digest(fs::read(&self.component)?));
        Initialization {
            profiles: &self.profiles,
            receipts: &receipts,
            operation,
            application: &self.application,
            consumer: &self.consumer,
            component: &self.component,
            component_digest: &digest,
        }
        .run(
            |adapter| {
                self.launches.set(self.launches.get() + 1);
                self.application.launch(&self.home, adapter)
            },
            || {
                // Other real installations belong to the user. Production uses the
                // complete installation scan; this fixture inspects only its App.
                ensure!(self.application.stopped()?, "fixture App still running");
                ensure!(
                    paths::codex_application(&self.profiles.directory, None)?
                        == self.application.application()
                );
                Ok(())
            },
        )
        .await
        .with_context(|| {
            let app_error = fs::read_to_string(self.home.join("fixture-app-error"))
                .map(|error| format!(": {error}"))
                .unwrap_or_default();
            format!(
                "fixture initialization after {} launch(es){app_error}",
                self.launches.get()
            )
        })
    }

    async fn wait(&self, name: &str) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !self.home.join(name).try_exists()? {
                if let Ok(error) = fs::read_to_string(self.home.join("fixture-app-error")) {
                    anyhow::bail!(
                        "fixture App failed waiting for {name} after {} launch(es): {error}",
                        self.launches.get()
                    );
                }
                sleep(Duration::from_millis(25)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| {
            format!(
                "fixture waiting for {name} after {} launch(es)",
                self.launches.get()
            )
        })?
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::write(self.home.join("bridge-disconnected"), b"cleanup");
        let _ = fs::write(self.home.join("stop-app"), b"cleanup");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run alone with CMB_TEST_CODEX, CMB_TEST_HOSTED_ADAPTER, CMB_TEST_HOSTED_LAUNCH_APP; redirects only this process HKCU"]
async fn production_cold_launch_reuses_one_writer_and_unknown_results_never_restart() -> Result<()>
{
    let _registry = Registry::isolated()?;
    let fixture = Fixture::new()?;
    let before = [
        fs::read(fixture.home.join("config.toml"))?,
        fs::read(fixture.home.join("auth.json"))?,
    ];
    let operation = Uuid::new_v4();
    fixture.initialize(operation).await?;
    fixture.wait("fixture-thread").await?;
    let endpoint = HostedEndpoint::discover(&fixture.home)
        .context("discover initialized fixture endpoint")?
        .context("initialized endpoint missing")?;
    let stale_active = fs::read(endpoint.record_path())?;
    ensure!(
        verify_ordinary_stopped(&fixture.home).is_err(),
        "live generation was treated as stopped"
    );
    let original = endpoint.processes().native.process.clone();
    drop(endpoint);
    fixture.initialize(operation).await?;
    fixture.initialize(Uuid::new_v4()).await?;
    ensure!(
        fixture.launches.get() == 1,
        "completed or live initialization relaunched the App"
    );
    ensure!(bridge_codex::hosted::windows::ordinary_status(&fixture.home)?.registered);
    let console = Console::new(fixture.profiles.directory.clone(), fixture.home.clone())?;
    console.action("desktopSessions",json!({"action":"toggle-client","provider":"codex","enabled":false,"quitDesktop":false})).await?;
    let status = bridge_codex::hosted::windows::ordinary_status(&fixture.home)?;
    ensure!(status.disabled && !status.registered);
    ensure!(
        bridge_platform::CodexLaunchEnvironment::open()?
            .capture()?
            .is_none()
    );
    fs::write(fixture.home.join("bridge-disconnected"), b"released")?;
    fixture.wait("app-survived").await?;
    ensure!(bridge_platform::process_generation_matches(
        original.pid,
        &original.creation_time_100ns.to_string(),
        None
    )?);
    console
        .action(
            "desktopSessions",
            json!({"action":"toggle-client","provider":"codex","enabled":true}),
        )
        .await?;
    ensure!(bridge_codex::hosted::windows::ordinary_status(&fixture.home)?.registered);
    ensure!(
        fixture.launches.get() == 1
            && bridge_platform::process_generation_matches(
                original.pid,
                &original.creation_time_100ns.to_string(),
                None
            )?
    );
    console.action("desktopSessions",json!({"action":"toggle-client","provider":"codex","enabled":false,"quitDesktop":false})).await?;
    ensure!(
        bridge_platform::CodexLaunchEnvironment::open()?
            .capture()?
            .is_none()
    );
    fs::write(fixture.home.join("stop-app"), b"normal EOF")?;
    fixture.wait("app-exited").await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !fixture.application.completely_stopped()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("first fixture App generation did not completely stop")??;
    ensure!(
        fs::read(fixture.home.join("config.toml"))? == before[0]
            && fs::read(fixture.home.join("auth.json"))? == before[1]
    );
    for name in [
        "bridge-disconnected",
        "app-survived",
        "stop-app",
        "app-exited",
        "fixture-thread",
    ] {
        fs::remove_file(fixture.home.join(name))?;
    }
    let files = bridge_platform::HostedFiles::open(&fixture.home, false)?
        .context("private files missing")?;
    files.replace(bridge_platform::HostedRecord::Active, None, &stale_active)?;
    drop(files);
    verify_ordinary_stopped(&fixture.home)?;
    fixture.initialize(Uuid::new_v4()).await?;
    fixture.wait("fixture-thread").await?;
    ensure!(
        fixture.launches.get() == 2,
        "stale generation did not permit one explicit cold recovery"
    );
    release_ordinary(&fixture.home)?;
    fs::write(fixture.home.join("bridge-disconnected"), b"recovered")?;
    fixture.wait("app-survived").await?;
    fs::write(fixture.home.join("stop-app"), b"normal EOF")?;
    fixture.wait("app-exited").await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !fixture.application.completely_stopped()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("recovered fixture App generation did not completely stop")??;
    ensure!(
        bridge_platform::CodexLaunchEnvironment::open()?
            .capture()?
            .is_none()
    );
    drop(console);
    drop(fixture);

    let fixture = Fixture::new()?;
    fs::write(fixture.home.join("simulate-unready"), b"no native writer")?;
    let first = Uuid::new_v4();
    ensure!(fixture.initialize(first).await.is_err());
    fixture.wait("fixture-started").await?;
    let receipts = Journal::open(&fixture.profiles.directory)?;
    ensure!(receipts.has_pending_codex_writes()?);
    ensure!(fixture.initialize(first).await.is_err());
    ensure!(fixture.initialize(Uuid::new_v4()).await.is_err());
    ensure!(fixture.launches.get() == 1, "unknown launch was replayed");
    fs::write(fixture.home.join("stop-app"), b"explicit test shutdown")?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !fixture.application.completely_stopped()? {
            sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("unready fixture App generation did not completely stop")??;
    ensure!(fixture.initialize(Uuid::new_v4()).await.is_err());
    ensure!(!receipts.has_pending_codex_writes()? && fixture.launches.get() == 1);
    release_ordinary(&fixture.home)?;
    ensure!(
        bridge_platform::CodexLaunchEnvironment::open()?
            .capture()?
            .is_none()
    );
    println!(
        "production cold launch verified: own bundled current CLI, one writer, UUID reuse, live reuse, default-client release, unchanged native files, App survival and EOF; uncertain launch blocks replay and account writes until observed exit, then requires a new confirmation; user environment is untouched"
    );
    Ok(())
}
