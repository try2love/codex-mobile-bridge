//! Local Claude Code account checks. No shell, project-supplied command or model call.
use super::{ClaudeCliStore, directory_identity, find_cli_executable};
use anyhow::{Context, Result, ensure};
use bridge_platform::verified_path::{FileIdentity, file_identity, is_reparse};
use serde::Deserialize;
use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

fn image_identity(path: &Path) -> Result<FileIdentity> {
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(metadata.is_file() && !is_reparse(&metadata) && path.canonicalize()? == path);
    file_identity(path, &metadata)
}

// npm installs the platform binary and bin/claude.exe as two directory entries
// for one file. Account changes must check processes launched through either name.
fn account_images(executable: &Path) -> Result<(FileIdentity, Option<PathBuf>)> {
    let image = image_identity(executable)?;
    if image.links == 1 {
        return Ok((image, None));
    }
    ensure!(image.links == 2 && executable.ends_with("@anthropic-ai/claude-code/bin/claude.exe"));
    let package = executable
        .ancestors()
        .nth(2)
        .context("Claude Code 安装目录无效")?;
    let modules = package
        .ancestors()
        .nth(2)
        .context("Claude Code 软件包目录无效")?;
    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => anyhow::bail!("Claude Code 平台无效"),
    };
    let binary = Path::new("@anthropic-ai")
        .join(format!("claude-code-win32-{arch}"))
        .join("claude.exe");
    for root in [package.join("node_modules"), modules.to_owned()] {
        let peer = root.join(&binary);
        if image_identity(&peer).is_ok_and(|other| other == image) {
            return Ok((image, Some(peer)));
        }
    }
    anyhow::bail!("无法核验 Claude Code 原生程序的所有链接")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthStatus {
    logged_in: bool,
    auth_method: String,
    config_directory: Option<PathBuf>,
}

async fn auth_status(executable: &Path, profile: &Path) -> Result<(i32, AuthStatus)> {
    let mut child = Command::new(executable)
        .args(["auth", "status", "--json"])
        .env("CLAUDE_CONFIG_DIR", profile)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_AUTOUPDATER", "1")
        .current_dir(profile)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("Claude Code 认证状态不可用")?
        .take(65537)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() <= 65536);
    let exit = child
        .wait()
        .await?
        .code()
        .context("Claude Code 认证检查异常结束")?;
    Ok((exit, serde_json::from_slice(&bytes)?))
}

impl ClaudeCliStore {
    pub fn account_executable(&self) -> Result<(PathBuf, FileIdentity)> {
        ensure!(self.origin == "local" && self.profile_dir.is_absolute());
        // An inherited provider can override settings.json for future sessions.
        for (key, value) in env::vars_os() {
            let key = key.to_string_lossy().to_ascii_uppercase();
            if !value.is_empty()
                && (key.starts_with("ANTHROPIC_")
                    || key.starts_with("CLAUDE_CODE_USE_")
                    || matches!(
                        key.as_str(),
                        "CLAUDE_CODE_OAUTH_TOKEN" | "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST"
                    ))
            {
                anyhow::bail!("Claude Code 接入由启动环境指定");
            }
        }
        let executable = find_cli_executable()?;
        let (image, _) = account_images(&executable)?;
        Ok((executable, image))
    }

    pub fn verify_account_idle(&self, executable: &Path) -> Result<()> {
        let (current, image) = self.account_executable()?;
        ensure!(current == executable);
        self.verify_registry(None, None)?;
        let (verified, peer) = account_images(executable)?;
        ensure!(verified == image);
        for path in std::iter::once(executable).chain(peer.as_deref()) {
            ensure!(
                bridge_platform::snapshot_processes_for_executable(path)?.is_empty(),
                "请先正常退出 Claude Code"
            );
        }
        ensure!(account_images(executable)? == (image, peer));
        Ok(())
    }

    pub async fn verify_account_auth(
        &self,
        executable: &Path,
        expected: Option<&str>,
        empty: &Path,
    ) -> Result<()> {
        ensure!(self.account_executable()?.0 == executable);
        let profile = &self.profile_dir;
        let (exit, status) =
            timeout(Duration::from_secs(10), auth_status(executable, profile)).await??;
        ensure!(
            exit == 0
                && status.logged_in
                && !status.auth_method.is_empty()
                && status.auth_method != "none"
                && expected.is_none_or(|method| method == status.auth_method)
        );
        if let Some(path) = status.config_directory {
            ensure!(
                path.is_absolute() && directory_identity(&path)? == directory_identity(profile)?
            );
        } else {
            // Older CLI builds omit configDirectory. An empty profile must be logged out.
            ensure!(empty.is_absolute() && empty.read_dir()?.next().is_none());
            let (exit, control) =
                timeout(Duration::from_secs(10), auth_status(executable, empty)).await??;
            ensure!(exit == 1 && !control.logged_in && control.auth_method == "none");
        }
        Ok(())
    }
}

#[test]
fn only_the_exact_npm_binary_pair_can_share_the_cli_image() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let modules = temp.path().canonicalize()?.join("node_modules");
    let package = modules.join("@anthropic-ai").join("claude-code");
    let exe = package.join("bin").join("claude.exe");
    std::fs::create_dir_all(exe.parent().unwrap())?;
    std::fs::write(&exe, "fixture")?;
    assert_eq!(account_images(&exe)?.1, None);
    let other = temp.path().join("other.exe");
    std::fs::hard_link(&exe, &other)?;
    assert!(account_images(&exe).is_err());
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    for base in [package.join("node_modules"), modules] {
        let peer = base
            .join("@anthropic-ai")
            .join(format!("claude-code-win32-{arch}"))
            .join("claude.exe");
        std::fs::create_dir_all(peer.parent().unwrap())?;
        std::fs::write(&peer, "fixture")?;
        assert!(account_images(&exe).is_err());
        std::fs::remove_file(&peer)?;
        std::fs::hard_link(&exe, &peer)?;
        assert!(account_images(&exe).is_err());
        std::fs::remove_file(&other)?;
        assert_eq!(account_images(&exe)?.1.as_ref(), Some(&peer));
        std::fs::hard_link(&exe, &other)?;
        std::fs::remove_file(peer)?;
    }
    Ok(())
}
