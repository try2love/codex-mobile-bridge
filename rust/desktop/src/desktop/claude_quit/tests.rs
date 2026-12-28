use super::*;
use bridge_storage::Directory;
use std::{env, fs, io, os::windows::process::CommandExt, path::Path, process::Command, ptr::null};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    System::{
        StationsAndDesktops::{CloseDesktop, CreateDesktopW},
        Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetExitCodeProcess,
            PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
        },
    },
};

const TEST: &str = "desktop::claude_quit::tests::inactive_desktop";
const FIXTURE: &str = "CMB_INACTIVE_CLAUDE_FIXTURE";

#[test]
fn request_binds_only_explicit_confirmation_and_excludes_busy_owners() {
    assert!(
        serde_json::from_value::<Request>(json!({"action":"claude-quit-preview", "pid":1}))
            .is_err()
    );
    let mut value = json!({"action":"claude-quit-confirm","token":Uuid::new_v4(),"confirmed":true});
    assert!(serde_json::from_value::<Request>(value.clone()).is_err());
    value["acknowledgeUnknown"] = json!(true);
    assert!(serde_json::from_value::<Request>(value.clone()).is_ok());
    value["executable"] = json!("other.exe");
    assert!(serde_json::from_value::<Request>(value).is_err());
    for state in [
        ClaudeRuntimeStatus::Starting,
        ClaudeRuntimeStatus::Running,
        ClaudeRuntimeStatus::ApprovalRequired,
        ClaudeRuntimeStatus::Interrupting,
        ClaudeRuntimeStatus::Closing,
        ClaudeRuntimeStatus::Failed,
    ] {
        assert!(!idle(state));
    }
}

struct Desktop(HANDLE);
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe { CloseDesktop(self.0) };
    }
}

struct Child(HANDLE);
impl Drop for Child {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Child {
    // Give both the UIA client and WPF an explicit inactive desktop. A failure
    // to create it must never fall back to the user's input desktop.
    fn launch(root: &Path, name: &str, binary: &Path, args: &str) -> Result<Self> {
        let mut desktop = wide(&format!("winsta0\\{name}"));
        let mut command = wide(&format!("\"{}\" {args}", binary.display()));
        let cwd = wide(root.to_str().context("fixture path")?);
        let system = env::var("SystemRoot")?;
        let mut environment = Vec::new();
        for (key, path) in [
            ("APPDATA", root.join("roaming")),
            (FIXTURE, root.to_owned()),
            ("LOCALAPPDATA", root.join("local")),
            ("ProgramFiles", root.join("programs")),
            ("SystemRoot", PathBuf::from(&system)),
            ("TEMP", root.to_owned()),
            ("TMP", root.to_owned()),
            ("USERPROFILE", root.to_owned()),
            ("windir", PathBuf::from(system)),
        ] {
            environment.extend(wide(&format!("{key}={}", path.display())));
        }
        environment.push(0);
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_mut_ptr(),
            ..Default::default()
        };
        let mut child = PROCESS_INFORMATION::default();
        if unsafe {
            CreateProcessW(
                null(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                environment.as_ptr().cast(),
                cwd.as_ptr(),
                &startup,
                &mut child,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        unsafe { CloseHandle(child.hThread) };
        Ok(Self(child.hProcess))
    }

    fn wait(&self, ms: u32) -> Result<()> {
        ensure!(
            unsafe { WaitForSingleObject(self.0, ms) } == WAIT_OBJECT_0,
            "fixture timeout"
        );
        let mut code = 0;
        ensure!(
            unsafe { GetExitCodeProcess(self.0, &mut code) } != 0 && code == 0,
            "fixture exited {code}"
        );
        Ok(())
    }
}

fn build_fixture(root: &Path) -> Result<PathBuf> {
    let framework = PathBuf::from(env::var_os("SystemRoot").unwrap())
        .join("Microsoft.NET/Framework64/v4.0.30319");
    let image = root.join("local/Programs/Claude/Claude.exe");
    fs::create_dir_all(image.parent().unwrap())?;
    let mut compiler = Command::new(framework.join("csc.exe"));
    compiler
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "/nologo",
            "/target:winexe",
            "/platform:x64",
            "/reference:System.Xaml.dll",
        ])
        .arg(format!("/out:{}", image.display()));
    for dll in [
        "PresentationFramework",
        "PresentationCore",
        "WindowsBase",
        "UIAutomationTypes",
        "UIAutomationProvider",
    ] {
        let path = framework.join("WPF").join(format!("{dll}.dll"));
        compiler.arg(format!("/reference:{}", path.display()));
    }
    let result = compiler
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"))
        .arg("windows-claude-quit.cs")
        .output()?;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    Ok(image)
}

fn exercise(root: &Path) -> Result<()> {
    let name = format!("BridgeQuit{}", Uuid::new_v4().simple());
    let desktop =
        Desktop(unsafe { CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, 0x01ff, null()) });
    ensure!(!desktop.0.is_null(), "{}", io::Error::last_os_error());
    let image = build_fixture(root)?;
    for mode in [
        "normal",
        "pending",
        "dispatch-error",
        "hidden-quit",
        "native-popup",
        "missing-quit",
        "separate",
        "expired",
        "changed",
    ] {
        fs::write(root.join("case"), mode)?;
        let suffix = if mode == "separate" {
            " --user-data-dir=elsewhere"
        } else {
            ""
        };
        let args = format!("{mode}.ready {mode}.stop {mode}.marker {mode}{suffix}");
        let app = Child::launch(root, &name, &image, &args)?;
        let result = (|| -> Result<()> {
            let driver = Child::launch(
                root,
                &name,
                &env::current_exe()?,
                &format!("--exact {TEST} --ignored --nocapture"),
            )?;
            driver.wait(30000)?;
            ensure!(
                fs::read_to_string(root.join("checked"))? == mode,
                "fixture command did not run"
            );
            Ok(())
        })();
        fs::write(root.join(format!("{mode}.stop")), "done")?;
        app.wait(5000)?;
        if let Err(error) = result {
            bail!(
                "{mode}: {error}, {}",
                fs::read_to_string(root.join("failure")).unwrap_or_default()
            );
        }
        let events = fs::read_to_string(root.join(format!("{mode}.marker"))).unwrap_or_default();
        match mode {
            "normal" | "pending" => assert_eq!(events, "exit\n"),
            "dispatch-error" => assert_eq!(events, "exit\nprovider-error\n"),
            _ => assert!(events.is_empty(), "unexpected {mode} operation: {events}"),
        }
    }
    Ok(())
}

async fn check_action(root: &Path, mode: &str) -> Result<()> {
    let ready = root.join(format!("{mode}.ready"));
    let until = Instant::now() + Duration::from_secs(10);
    while !ready.is_file() {
        ensure!(Instant::now() < until, "WPF startup timeout");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let console = Console::new(Directory::open(root.join("profile"))?, root.join("codex"))?;
    let list = console
        .action("desktopSessions", json!({"action":"list"}))
        .await?;
    ensure!(
        list["clients"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "claude" && row["canConfirmQuit"] == true)
    );
    let preview = console
        .action("desktopSessions", json!({"action":"claude-quit-preview"}))
        .await;
    if matches!(mode, "separate" | "hidden-quit") {
        let blocked = preview?;
        ensure!(blocked["canQuit"] == false && blocked.get("token").is_none());
        return Ok(());
    }
    let preview = preview?;
    ensure!(preview["canQuit"] == true && preview["requiresUnknownConfirmation"] == true);
    let image = root
        .join("local/Programs/Claude/Claude.exe")
        .canonicalize()?;
    let expected = ClaudeDesktopTarget::inspect(&image)
        .map_err(anyhow::Error::msg)?
        .context("fixture missing")?;
    let mut pending = console.claude_quit.review.lock().await;
    let ticket = pending.as_mut().context("missing review")?;
    ensure!(ticket.snapshot.target == expected);
    if mode == "expired" {
        ticket.expires = Instant::now();
    }
    drop(pending);
    let mut confirm = json!({"action":"claude-quit-confirm","token":preview["token"],"confirmed":true,"acknowledgeUnknown":false});
    ensure!(
        console
            .action("desktopSessions", confirm.clone())
            .await
            .is_err()
    );
    confirm["acknowledgeUnknown"] = json!(true);
    if mode == "changed" {
        fs::write(root.join("changed.stop"), "stop")?;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let result = console.action("desktopSessions", confirm.clone()).await;
    if matches!(mode, "normal" | "dispatch-error") {
        result?;
    } else if mode == "pending" {
        let error = result.expect_err("must not dismiss a native dialog");
        ensure!(error.to_string().contains("对话框"), "{error}");
    } else {
        ensure!(result.is_err());
    }
    ensure!(console.action("desktopSessions", confirm).await.is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Windows interactive station and the .NET Framework WPF compiler"]
async fn inactive_desktop() -> Result<()> {
    let Some(root) = env::var_os(FIXTURE) else {
        let root = tempfile::tempdir()?;
        return exercise(root.path());
    };
    let root = PathBuf::from(root);
    ensure!(
        env::current_dir()? == root
            && env::var_os("LOCALAPPDATA") == Some(root.join("local").into_os_string())
    );
    let mode = fs::read_to_string(root.join("case"))?;
    if let Err(err) = check_action(&root, &mode).await {
        fs::write(root.join("failure"), format!("{err:#}"))?;
        return Err(err);
    }
    fs::write(root.join("checked"), mode)?;
    Ok(())
}
