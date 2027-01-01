//! Verified GUI selection and explicit launch. Process names never prove ownership.
use super::{UnixProcess, files::pin_hosted_image};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
const CHANGED: &str = "Codex 桌面应用或内置运行时已变化，请重新检查程序路径";
#[cfg(target_os = "linux")]
mod xdg;

fn identity(file: &File) -> Result<(u64, u64, u64, i64, i64)> {
    let m = file.metadata()?;
    Ok((m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

pub struct Application {
    application: PathBuf,
    native: PathBuf,
    pins: [File; 2],
    #[cfg(target_os = "linux")]
    entry: Option<xdg::Entry>,
}
impl Application {
    pub fn discover(selected: Option<&Path>) -> Result<Self> {
        if let Some(path) = selected.filter(|p| !p.as_os_str().is_empty()) {
            return Self::open(path);
        }
        let mut paths = default_paths();
        paths.retain(|p| p.exists());
        let mut candidates = paths
            .into_iter()
            .map(|p| Self::open(&p))
            .collect::<Result<Vec<_>>>()?;
        candidates.sort_by(|a, b| a.application.cmp(&b.application));
        candidates.dedup_by(|a, b| a.application == b.application);
        ensure!(
            candidates.len() == 1,
            "请在程序路径设置中选择唯一的 Codex 桌面应用"
        );
        Ok(candidates.remove(0))
    }
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), CHANGED);
        #[cfg(target_os = "linux")]
        let entry = path
            .extension()
            .is_some_and(|p| p == "desktop")
            .then(|| xdg::Entry::open(path))
            .transpose()?;
        #[cfg(target_os = "linux")]
        let path = entry.as_ref().map_or(path, |e| e.executable());
        let (application, resources) = application_paths(path)?;
        #[cfg(target_os = "macos")]
        let candidates = [
            resources.join("codex-cli/CodexCLI.app/Contents/MacOS/codex"),
            resources.join("codex"),
        ];
        #[cfg(target_os = "linux")]
        let candidates = [
            resources.join("codex-cli/bin/codex"),
            resources.join("codex"),
        ];
        let mut native = candidates
            .into_iter()
            .filter(|p| p.is_file())
            .collect::<Vec<_>>();
        ensure!(native.len() == 1, CHANGED);
        let native = native.remove(0).canonicalize()?;
        ensure!(
            native.starts_with(resources.canonicalize()?) && native != application,
            CHANGED
        );
        let pins = [pin_hosted_image(&application)?, pin_hosted_image(&native)?];
        let value = Self {
            application,
            native,
            pins,
            #[cfg(target_os = "linux")]
            entry,
        };
        value.verify()?;
        Ok(value)
    }
    pub fn application(&self) -> &Path {
        &self.application
    }
    pub fn native(&self) -> &Path {
        &self.native
    }
    pub fn selection(&self) -> &Path {
        #[cfg(target_os = "linux")]
        if let Some(entry) = &self.entry {
            return entry.path();
        }
        #[cfg(target_os = "macos")]
        return self
            .application
            .ancestors()
            .nth(3)
            .expect("verified app bundle");
        #[cfg(target_os = "linux")]
        &self.application
    }
    pub fn system_launcher(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            true
        }
        #[cfg(target_os = "linux")]
        {
            self.entry.is_some()
        }
    }
    pub fn launched_process(&self, child: &Child) -> Result<Option<UnixProcess>> {
        self.verify()?;
        if self.system_launcher() {
            let mut candidates = processes_for(&self.application)?;
            let roots = candidates
                .iter()
                .map(|p| p.pid)
                .collect::<std::collections::HashSet<_>>();
            candidates.retain(|p| !roots.contains(&p.parent_pid));
            ensure!(
                candidates.len() <= 1,
                "出现多个 Codex 桌面进程，启动结果待核验"
            );
            return Ok(candidates.pop());
        }
        match UnixProcess::inspect(child.id()) {
            Ok(process) if process.image_path == self.application => Ok(Some(process)),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub fn verify(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(entry) = &self.entry {
            entry.verify()?;
        }
        for (path, pin) in [
            (&self.application, &self.pins[0]),
            (&self.native, &self.pins[1]),
        ] {
            ensure!(
                identity(pin)? == identity(&pin_hosted_image(path)?)?,
                CHANGED
            );
        }
        Ok(())
    }
    pub fn stopped(&self) -> Result<bool> {
        self.verify()?;
        Ok(processes_for(&self.application)?.is_empty() && processes_for(&self.native)?.is_empty())
    }
    pub fn launch(&self, home: &Path, adapter: &Path) -> Result<Child> {
        self.verify()?;
        ensure!(self.stopped()?, "请先正常退出 Codex 桌面应用，再初始化连接");
        let _adapter = pin_hosted_image(adapter)?;
        #[cfg(target_os = "linux")]
        let mut command = if let Some(entry) = &self.entry {
            let mut command = Command::new("/usr/bin/gio");
            command.arg("launch").arg(entry.path());
            command
        } else {
            Command::new(&self.application)
        };
        #[cfg(target_os = "macos")]
        let mut command = {
            use std::ffi::OsString;
            let mut command = Command::new("/usr/bin/open");
            command.args(["-W", "-n", "-a"]).arg(self.selection());
            for (key, value) in [
                ("CODEX_HOME=", home),
                ("CODEX_CLI_PATH=", adapter),
                ("CODEX_SQLITE_HOME=", home),
            ] {
                let mut variable = OsString::from(key);
                variable.push(value);
                command.arg("--env").arg(variable);
            }
            command
        };
        let child = command
            .env("CODEX_HOME", home)
            .env("CODEX_CLI_PATH", adapter)
            .env_remove("CODEX_SQLITE_HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(child)
    }
}

/// A utility process is admitted only from the selected application image or its signed bundle.
pub fn verify_utility(application: &Path, utility: &UnixProcess) -> Result<()> {
    utility.verify()?;
    #[cfg(target_os = "linux")]
    ensure!(utility.image_path == application.canonicalize()?, CHANGED);
    #[cfg(target_os = "macos")]
    {
        let bundle = application
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .context(CHANGED)?;
        ensure!(
            utility
                .image_path
                .starts_with(bundle.join("Contents/Frameworks")),
            CHANGED
        );
        let _pin = pin_hosted_image(&utility.image_path)?;
        let signed = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "-R", "=anchor apple generic and identifier \"com.openai.codex.helper\" and certificate leaf[subject.OU] = \"2DC432GLL2\""])
            .arg(&utility.image_path)
            .output()?;
        ensure!(
            signed.status.success(),
            "Codex utility 的应用归属或 OpenAI 签名无效"
        );
    }
    utility.verify()?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn default_paths() -> Vec<PathBuf> {
    let mut paths = vec![
        PathBuf::from("/Applications/Codex.app"),
        PathBuf::from("/Applications/ChatGPT.app"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        paths.extend(
            ["Codex.app", "ChatGPT.app"].map(|p| PathBuf::from(&home).join("Applications").join(p)),
        );
    }
    if let Ok(found) = Command::new("/usr/bin/mdfind")
        .arg("kMDItemCFBundleIdentifier == 'com.openai.codex'")
        .output()
        && found.status.success()
        && found.stdout.len() <= 64 * 1024
        && let Ok(text) = std::str::from_utf8(&found.stdout)
    {
        paths.extend(
            text.lines()
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && p.extension().is_some_and(|v| v == "app")),
        );
    }
    paths.retain(|path| {
        Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleIdentifier"])
            .arg(path.join("Contents/Info.plist"))
            .output()
            .is_ok_and(|out| out.status.success() && out.stdout == b"com.openai.codex\n")
    });
    paths
}
#[cfg(target_os = "linux")]
fn default_paths() -> Vec<PathBuf> {
    let mut paths = xdg::candidates();
    paths.extend(
        [
            "/opt/Codex/codex",
            "/opt/codex/codex",
            "/usr/lib/codex/codex",
        ]
        .map(PathBuf::from),
    );
    paths
}
#[cfg(target_os = "macos")]
fn application_paths(path: &Path) -> Result<(PathBuf, PathBuf)> {
    let bundle = if path.extension().is_some_and(|p| p == "app") {
        path.to_owned()
    } else {
        path.ancestors()
            .find(|p| p.extension().is_some_and(|p| p == "app"))
            .context(CHANGED)?
            .to_owned()
    }
    .canonicalize()?;
    let plist = bundle.join("Contents/Info.plist");
    let read = |key: &str| -> Result<String> {
        let result = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", key])
            .arg(&plist)
            .output()?;
        ensure!(
            result.status.success() && result.stdout.len() < 1024,
            CHANGED
        );
        Ok(String::from_utf8(result.stdout)?.trim().to_owned())
    };
    ensure!(
        read("Print :CFBundleIdentifier")? == "com.openai.codex",
        CHANGED
    );
    let name = read("Print :CFBundleExecutable")?;
    ensure!(
        !name.is_empty() && !name.contains(['/', '\\', '\0']) && name != "." && name != "..",
        CHANGED
    );
    let signed = Command::new("/usr/bin/codesign").args(["--verify", "--strict", "-R", "=anchor apple generic and identifier \"com.openai.codex\" and certificate leaf[subject.OU] = \"2DC432GLL2\""]).arg(&bundle).output()?;
    ensure!(signed.status.success(), "Codex 桌面应用的 OpenAI 签名无效");
    let application = bundle.join("Contents/MacOS").join(name).canonicalize()?;
    if !path.extension().is_some_and(|p| p == "app") {
        ensure!(path.canonicalize()? == application, CHANGED);
    }
    Ok((application, bundle.join("Contents/Resources")))
}
#[cfg(target_os = "linux")]
fn application_paths(path: &Path) -> Result<(PathBuf, PathBuf)> {
    let application = path.canonicalize()?;
    ensure!(
        application
            .file_name()
            .is_some_and(|p| p == "codex" || p == "Codex"),
        CHANGED
    );
    let resources = application.parent().context(CHANGED)?.join("resources");
    let archive = crate::open_readonly_file_nofollow(&resources.join("app.asar"))?;
    ensure!(
        archive.metadata()?.is_file() && archive.metadata()?.len() > 0,
        CHANGED
    );
    Ok((application, resources))
}

/// ps only enumerates candidates. Every matching image is proved again by the kernel.
pub fn processes_for(image: &Path) -> Result<Vec<UnixProcess>> {
    let image = image.canonicalize()?;
    let output = Command::new("/bin/ps")
        .args([
            "-U",
            &crate::secure_fs::effective_uid().to_string(),
            "-o",
            "pid=",
        ])
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() <= 1024 * 1024,
        "无法核验 Codex 桌面进程，请稍后重试"
    );
    let mut matches = Vec::new();
    for value in std::str::from_utf8(&output.stdout)?.split_whitespace() {
        let pid: u32 = value.parse()?;
        match process_image(pid) {
            Ok(path) if path == image => match UnixProcess::inspect(pid) {
                Ok(process) => {
                    ensure!(process.image_path == image, CHANGED);
                    matches.push(process);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            },
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    && protected_unrelated(pid, &image)? => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(matches)
}
#[cfg(target_os = "linux")]
fn protected_unrelated(pid: u32, image: &Path) -> Result<bool> {
    use std::os::unix::ffi::OsStrExt;
    // User systemd/PAM processes are nondumpable. A different kernel comm only
    // excludes an unreadable candidate; it can never establish App ownership.
    let name = std::fs::read(format!("/proc/{pid}/comm"))?;
    let name = name.strip_suffix(b"\n").unwrap_or(&name);
    let expected = image.file_name().context(CHANGED)?.as_bytes();
    Ok(!name.eq_ignore_ascii_case(&expected[..expected.len().min(15)]))
}
#[cfg(target_os = "macos")]
fn protected_unrelated(_pid: u32, _image: &Path) -> Result<bool> {
    Ok(false)
}
#[cfg(target_os = "linux")]
fn process_image(pid: u32) -> std::io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
}

#[cfg(target_os = "macos")]
fn process_image(pid: u32) -> std::io::Result<PathBuf> {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};
    let mut bytes = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the output buffer is writable and its full capacity is supplied.
    let count =
        unsafe { libc::proc_pidpath(pid as i32, bytes.as_mut_ptr().cast(), bytes.len() as u32) };
    if count <= 0 {
        return Err(super::process_error());
    }
    let path = CStr::from_bytes_until_nul(&bytes).map_err(std::io::Error::other)?;
    Ok(Path::new(std::ffi::OsStr::from_bytes(path.to_bytes())).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "read-only check of the current user's installed OpenAI-signed Codex App"]
    fn installed_app_uses_bundle_identity_and_its_own_native_runtime() -> Result<()> {
        let application = Application::discover(None)?;
        application.verify()?;
        assert!(application.native().starts_with(application.selection()));
        let mut magic = [0; 4];
        std::io::Read::read_exact(&mut File::open(application.native())?, &mut magic)?;
        assert!(
            matches!(
                magic,
                [0xcf, 0xfa, 0xed, 0xfe]
                    | [0xfe, 0xed, 0xfa, 0xcf]
                    | [0xca, 0xfe, 0xba, 0xbe]
                    | [0xbe, 0xba, 0xfe, 0xca]
            ),
            "the selected runtime must be a Mach-O executable, not the CLI shell wrapper"
        );
        let reopened = Application::open(application.selection())?;
        assert_eq!(reopened.application(), application.application());
        for native in processes_for(application.native())? {
            let parent = UnixProcess::inspect(native.parent_pid)?;
            if let Ok(app) = UnixProcess::inspect(parent.parent_pid)
                && app.image_path == application.application()
            {
                parent.verify_child_of(&app)?;
                verify_utility(application.application(), &parent)?;
            }
        }
        let _ = application.stopped()?;
        Ok(())
    }
    #[test]
    fn enumeration_proves_the_exact_current_image_and_process_generation() -> Result<()> {
        let image = std::env::current_exe()?.canonicalize()?;
        let processes = processes_for(&image)?;
        let current = processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .context("current process not found")?;
        assert_eq!(*current, UnixProcess::current()?);
        current.verify()?;
        Ok(())
    }
    #[test]
    fn utility_rejects_a_process_outside_the_selected_application() -> Result<()> {
        let process = UnixProcess::current()?;
        assert!(verify_utility(Path::new("/bin/true"), &process).is_err());
        Ok(())
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn selected_gui_binds_its_own_native_image_and_detects_replacement() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir_in("/tmp")?;
        let root = temp.path().canonicalize()?;
        let app = root.join("codex");
        std::fs::create_dir(root.join("resources"))?;
        let native = root.join("resources/codex");
        for path in [&app, &native] {
            std::fs::copy("/bin/true", path)?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        }
        std::fs::write(root.join("resources/app.asar"), b"fixture")?;
        let application = Application::open(&app)?;
        assert_eq!(application.native(), native);
        assert!(application.stopped()?);
        let descriptor = root.join("codex.desktop");
        std::fs::write(
            &descriptor,
            format!(
                "[Desktop Entry]\nType=Application\nExec=\"{}\" %U\n",
                app.display()
            ),
        )?;
        let xdg = Application::open(&descriptor)?;
        assert_eq!(xdg.application(), app);
        assert_eq!(xdg.selection(), descriptor);
        assert!(xdg.system_launcher());
        let next_descriptor = root.join("next.desktop");
        std::fs::write(
            &next_descriptor,
            b"[Desktop Entry]\nType=Application\nExec=/tmp/foreign\n",
        )?;
        std::fs::rename(next_descriptor, descriptor)?;
        assert!(xdg.verify().is_err());
        let replacement = root.join("replacement");
        std::fs::copy("/bin/true", &replacement)?;
        std::fs::rename(replacement, native)?;
        assert!(application.verify().is_err());
        assert!(Application::open(Path::new("/bin/true")).is_err());
        Ok(())
    }
}
