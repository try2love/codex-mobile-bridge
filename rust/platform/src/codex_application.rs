//! Bind an ordinary launch to the selected Desktop and its own bundled CLI.
use crate::{
    DefaultApplication, LocalDirectoryIdentity,
    client_install::{bundled_codex_runtime, hosted_image_directory},
    identify_default_application, pin_hosted_image, snapshot_processes_for_executable,
    verified_path,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const CHANGED: &str = "Codex 桌面程序或内置 CLI 已变化，请重新核对程序路径";
mod quit_target;
pub use quit_target::CodexDesktopQuitTarget;

pub struct CodexDesktopApplication {
    application: PathBuf,
    native: PathBuf,
    root: LocalDirectoryIdentity,
    resources: LocalDirectoryIdentity,
    _images: [File; 2],
}

impl CodexDesktopApplication {
    pub fn open(application: &Path) -> Result<Self> {
        let (kind, application) = identify_default_application(application).context(CHANGED)?;
        ensure!(kind == DefaultApplication::Codex, CHANGED);
        let native =
            bundled_codex_runtime(application.parent().context(CHANGED)?)?.context(CHANGED)?;
        let images = [pin_hosted_image(&application)?, pin_hosted_image(&native)?];
        let value = Self {
            root: hosted_image_directory(&application)?,
            resources: hosted_image_directory(&native)?,
            application,
            native,
            _images: images,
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

    pub fn verify(&self) -> Result<()> {
        let root = self.application.parent().context(CHANGED)?;
        ensure!(
            bundled_codex_runtime(root)?.as_deref() == Some(self.native.as_path())
                && hosted_image_directory(&self.application)? == self.root
                && hosted_image_directory(&self.native)? == self.resources
                && crate::opened_file_path(&self._images[0])? == self.application
                && crate::opened_file_path(&self._images[1])? == self.native,
            CHANGED
        );
        Ok(())
    }

    pub fn stopped(&self) -> Result<bool> {
        self.verify()?;
        Ok(snapshot_processes_for_executable(&self.application)?.is_empty())
    }

    /// Only reconciliation needs all bundled native invocations to be absent.
    pub fn completely_stopped(&self) -> Result<bool> {
        Ok(self.stopped()? && snapshot_processes_for_executable(&self.native)?.is_empty())
    }

    /// No shell, caller-supplied arguments, daemon or kill-on-drop ownership.
    pub fn launch(&self, home: &Path, adapter: &Path) -> Result<Child> {
        self.verify()?;
        let _home = verified_path::directory_identity(home)?;
        let _adapter = pin_hosted_image(adapter)?;
        ensure!(self.stopped()?, "请先正常退出 Codex 桌面应用，再初始化连接");
        Command::new(&self.application)
            .current_dir(self.application.parent().context(CHANGED)?)
            .env("CODEX_HOME", home)
            .env("CODEX_SQLITE_HOME", home)
            .env("CODEX_CLI_PATH", adapter)
            .env_remove("CMB_CODEX_DESKTOP_CONFIGURATION")
            .env_remove("ELECTRON_RUN_AS_NODE")
            .env_remove("NODE_OPTIONS")
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("未能启动选定 Codex 桌面应用")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    #[test]
    #[ignore = "read-only check with the current user's registered Codex MSIX installation"]
    fn registered_msix_pins_the_selected_gui_and_its_bundled_runtime() -> Result<()> {
        let native = crate::registered_codex_runtime().context("registered Codex CLI missing")?;
        let root = native.parent().and_then(Path::parent).context(CHANGED)?;
        let installed = crate::client_install_snapshot()?;
        let gui = installed
            .clients
            .into_iter()
            .find(|row| row.id == crate::ClientInstallId::Codex)
            .context("Codex row missing")?
            .executables
            .into_iter()
            .map(PathBuf::from)
            .find(|exe| exe.parent() == Some(root))
            .context("registered Codex GUI missing")?;
        let selected = CodexDesktopApplication::open(&gui)?;
        assert_eq!(selected.application(), gui);
        assert_eq!(selected.native(), native);
        let _ = selected.stopped()?;
        selected.verify()
    }

    #[test]
    fn selected_app_requires_its_own_cli_and_pins_both_images() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = PathBuf::from(env::var_os("SystemRoot").context("Windows root missing")?)
            .join("System32/sort.exe");
        let app = root.path().join("Codex.exe");
        fs::copy(&source, &app)?;
        fs::create_dir(root.path().join("resources"))?;
        fs::write(root.path().join("resources/app.asar"), b"fixture")?;
        assert!(CodexDesktopApplication::open(&app).is_err());
        let native = root.path().join("resources/codex.exe");
        std::os::windows::fs::symlink_file(&source, &native)?;
        assert!(CodexDesktopApplication::open(&app).is_err());
        fs::remove_file(&native)?;
        fs::copy(&source, &native)?;
        let selected = CodexDesktopApplication::open(&app)?;
        assert_eq!(selected.native(), native.canonicalize()?);
        assert!(selected.completely_stopped()?);
        assert!(fs::write(&app, b"replacement").is_err());
        assert!(fs::remove_file(&native).is_err());
        selected.verify()?;
        Ok(())
    }
}
