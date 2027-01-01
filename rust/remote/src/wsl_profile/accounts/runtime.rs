//! Switching is a cold operation. Never stop a client or decide that an idle
//! daemon can safely pick up new credentials.
use super::read_file;
use crate::{cursor_key::write_receipt_directory, write_receipts::WriteReceipts};
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_transport::WslSwitchBlocker as Blocker;
use std::{env, fs, io::ErrorKind, os::unix::fs::MetadataExt, path::Path};

pub(super) fn blocker(provider: WslProvider, directory: &Path) -> Option<Blocker> {
    check(provider, directory).unwrap_or(Some(Blocker::Unknown))
}

fn check(provider: WslProvider, directory: &Path) -> Result<Option<Blocker>> {
    let uid = unsafe { libc::geteuid() };
    let (_, home) = super::super::linux_user(uid)?;
    ensure!(home.is_absolute() && home.canonicalize()? == home);
    if has_override(provider, &home, uid)? {
        return Ok(Some(Blocker::Override));
    }
    if provider == WslProvider::Codex {
        let state = home.join(".local/state");
        for path in [home.join(".local"), state.clone()] {
            match path.symlink_metadata() {
                Err(e) if e.kind() == ErrorKind::NotFound => break,
                result => {
                    let meta = result?;
                    ensure!(meta.is_dir() && meta.uid() == uid && meta.mode() & 0o022 == 0);
                }
            }
        }
        if WriteReceipts::has_unknown(&write_receipt_directory(&state))? {
            return Ok(Some(Blocker::Pending));
        }
    }
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let path = entry.path();
        match uses_profile(&path, provider, directory, uid) {
            Ok(true) => return Ok(Some(Blocker::Running)),
            Ok(false) => (),
            Err(_) if !path.try_exists()? => (),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

fn has_override(provider: WslProvider, home: &Path, uid: u32) -> Result<bool> {
    let keys: &[&str] = match provider {
        WslProvider::Codex => &["OPENAI_API_KEY", "OPENAI_BASE_URL", "CODEX_API_KEY"],
        WslProvider::Claude => &[
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ],
    };
    if keys
        .iter()
        .any(|key| env::var_os(key).is_some_and(|v| !v.is_empty()))
    {
        return Ok(true);
    }
    for name in [
        ".profile",
        ".bash_profile",
        ".bashrc",
        ".zprofile",
        ".zshrc",
        ".zshenv",
    ] {
        let Some(contents) = read_file(&home.join(name), uid)? else {
            continue;
        };
        for line in std::str::from_utf8(&contents)?.lines() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            if keys.iter().any(|key| {
                line.split(key)
                    .skip(1)
                    .any(|s| s.trim_start().starts_with('='))
            }) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn native_name(provider: WslProvider, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    match provider {
        WslProvider::Codex => {
            matches!(
                name,
                "codex" | "codex.js" | "codex.exe" | "codex-app-server"
            ) || path.contains("/@openai/codex/")
        }
        WslProvider::Claude => {
            matches!(name, "claude" | "claude.js" | "claude.exe")
                || path.contains("/@anthropic-ai/claude-code/")
                || path.contains("/.local/share/claude/versions/")
        }
    }
}

fn uses_profile(proc: &Path, provider: WslProvider, directory: &Path, uid: u32) -> Result<bool> {
    if proc.metadata()?.uid() != uid {
        return Ok(false);
    }
    let cmd = fs::read(proc.join("cmdline"))?;
    if cmd.is_empty() {
        let stat = fs::read_to_string(proc.join("stat"))?;
        return Ok(!stat
            .rsplit_once(')')
            .is_some_and(|(_, fields)| fields.starts_with(" Z ")));
    }
    let comm = fs::read_to_string(proc.join("comm"))?;
    let candidate = native_name(provider, comm.trim())
        || cmd
            .split(|&b| b == 0)
            .take(3)
            .any(|arg| native_name(provider, &String::from_utf8_lossy(arg)));
    let image = fs::read_link(proc.join("exe"))?;
    if !candidate && !native_name(provider, &image.to_string_lossy()) {
        return Ok(false);
    }
    ensure!(image.is_absolute() && !image.starts_with("/mnt"));
    let (variable, default) = match provider {
        WslProvider::Codex => ("CODEX_HOME", ".codex"),
        WslProvider::Claude => ("CLAUDE_CONFIG_DIR", ".claude"),
    };
    let environ = zeroize::Zeroizing::new(fs::read(proc.join("environ"))?);
    let field = |key: &str| {
        environ
            .split(|&b| b == 0)
            .find_map(|pair| pair.strip_prefix(key.as_bytes())?.strip_prefix(b"="))
    };
    let root = if let Some(path) = field(variable) {
        Path::new(std::str::from_utf8(path)?).to_owned()
    } else {
        Path::new(std::str::from_utf8(
            field("HOME").context("unknown runtime home")?,
        )?)
        .join(default)
    };
    ensure!(root.is_absolute() && image == fs::read_link(proc.join("exe"))?);
    Ok(root.canonicalize()? == directory)
}
