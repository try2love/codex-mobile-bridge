//! WSL registration never opens a session store or creates helper state.
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_transport::{WslProfileOperation, WslProfileProof, serve_wsl_profile};
use std::{
    env,
    ffi::{CStr, CString},
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

mod accounts;

pub async fn serve() -> Result<()> {
    let arguments: Vec<_> = env::args_os().skip(2).collect();
    ensure!(arguments.len() == 2, "invalid WSL arguments");
    let user = arguments[0].to_str().context("invalid user")?;
    let path = Path::new(&arguments[1]);
    serve_wsl_profile(
        tokio::io::stdin(),
        tokio::io::stdout(),
        async |provider, operation| inspect(provider, user, path, operation).await,
    )
    .await
}

pub(crate) fn linux_user(uid: u32) -> Result<(String, PathBuf)> {
    let mut buffer = vec![0u8; 65536];
    let mut user = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // getpwuid_r stores both strings in buffer, copied before it goes out of scope.
    let status = unsafe {
        libc::getpwuid_r(
            uid,
            user.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    ensure!(
        status == 0 && found == user.as_mut_ptr(),
        "unknown Linux user"
    );
    let value = unsafe { user.assume_init() };
    ensure!(value.pw_uid == uid && !value.pw_name.is_null() && !value.pw_dir.is_null());
    let name = unsafe { CStr::from_ptr(value.pw_name) }
        .to_str()?
        .to_owned();
    let home = unsafe { CStr::from_ptr(value.pw_dir) }.to_str()?;
    Ok((name, PathBuf::from(home)))
}

fn accessible(path: &Path, mode: i32) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

pub(crate) fn verified_directory(path: &Path, uid: u32) -> Result<(PathBuf, fs::Metadata)> {
    let raw = path.to_str().context("invalid WSL directory")?;
    ensure!(
        raw.starts_with('/')
            && !raw.starts_with("//")
            && !raw.contains('\\')
            && raw.len() <= 4096
            && !raw.chars().any(char::is_control)
    );
    let directory = path.canonicalize()?;
    let metadata = directory.symlink_metadata()?;
    ensure!(
        directory != Path::new("/")
            && metadata.is_dir()
            && metadata.uid() == uid
            && accessible(&directory, libc::R_OK | libc::X_OK),
        "unverified WSL directory"
    );
    Ok((directory, metadata))
}

fn codex_marker(directory: &Path) -> bool {
    [
        ("config.toml", false),
        ("auth.json", false),
        ("sessions", true),
        ("app-server-control", true),
    ]
    .iter()
    .any(|(name, folder)| {
        directory.join(name).symlink_metadata().is_ok_and(|meta| {
            if *folder {
                meta.is_dir()
            } else {
                meta.is_file()
            }
        })
    })
}

pub(crate) fn native_executable(path: &Path, node: Option<&Path>) -> bool {
    let Ok(resolved) = path.canonicalize() else {
        return false;
    };
    let on_windows_disk = resolved
        .strip_prefix("/mnt")
        .ok()
        .and_then(|p| p.iter().next())
        .is_some_and(|drive| drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic());
    if on_windows_disk
        || resolved.extension().is_some_and(|ext| {
            ["exe", "cmd", "bat"]
                .iter()
                .any(|bad| ext.eq_ignore_ascii_case(bad))
        })
        || !accessible(&resolved, libc::X_OK)
    {
        return false;
    }
    let mut header = Vec::new();
    let Ok(file) = open_regular(&resolved) else {
        return false;
    };
    if file.take(8192).read_to_end(&mut header).is_err() {
        return false;
    }
    if header.starts_with(b"\x7fELF") {
        return true;
    }
    if !header.starts_with(b"#!") {
        return false;
    }
    let text = String::from_utf8_lossy(&header).to_lowercase();
    if ["claude.exe", "node.exe", "cmd.exe", "powershell.exe"]
        .iter()
        .any(|name| text.contains(name))
    {
        return false;
    }
    !text
        .lines()
        .next()
        .is_some_and(|line| line.contains("node"))
        || node.is_some_and(|node| native_executable(node, None))
}

fn open_regular(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    ensure!(file.metadata()?.is_file());
    Ok(file)
}

fn claude_installed(home: &Path) -> bool {
    let mut bins: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|path| path.is_absolute())
        .take(128)
        .collect();
    let node = bins
        .iter()
        .map(|bin| bin.join("node"))
        .find(|path| accessible(path, libc::X_OK));
    bins.extend([
        home.join(".local/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".npm-global/bin"),
    ]);
    if let Ok(versions) = fs::read_dir(home.join(".nvm/versions/node")) {
        bins.extend(
            versions
                .take(64)
                .flatten()
                .map(|version| version.path().join("bin")),
        );
    }
    bins.iter()
        .any(|bin| native_executable(&bin.join("claude"), node.as_deref()))
}

pub(crate) async fn windows_path(directory: &Path) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::process::Command::new("/usr/bin/wslpath")
            .arg("-w")
            .arg(directory)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    ensure!(output.status.success() && output.stdout.len() <= 32768);
    let result = std::str::from_utf8(&output.stdout)?.trim_end_matches(['\n', '\r']);
    ensure!(!result.is_empty() && !result.chars().any(char::is_control));
    Ok(result.into())
}

async fn inspect(
    provider: WslProvider,
    user: &str,
    path: &Path,
    operation: WslProfileOperation,
) -> Result<WslProfileProof> {
    let uid = unsafe { libc::getuid() };
    ensure!(uid == unsafe { libc::geteuid() });
    let (name, home) = linux_user(uid)?;
    ensure!(name == user, "WSL user mismatch");
    let (directory, before) = verified_directory(path, uid)?;
    ensure!(
        !directory.starts_with("/mnt"),
        "WSL configuration must be on Linux storage"
    );
    let windows_directory = windows_path(&directory).await?;
    let accounts = if matches!(operation, WslProfileOperation::Register) {
        match provider {
            WslProvider::Codex => ensure!(codex_marker(&directory)),
            WslProvider::Claude => ensure!(claude_installed(&home)),
        }
        None
    } else {
        ensure!(path == directory);
        Some(accounts::access(&directory, &before, provider, operation).await?)
    };
    let (verified, after) = verified_directory(path, uid)?;
    ensure!(directory == verified && before.dev() == after.dev() && before.ino() == after.ino());
    Ok(WslProfileProof {
        provider,
        user: name,
        directory: directory
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!("non-Unicode path"))?,
        windows_directory,
        accounts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn explicit_profile_checks_user_directory_markers_and_native_cli_without_running_it()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("user config");
        fs::create_dir(&home)?;
        let alias = root.path().join("alias");
        symlink(&home, &alias)?;
        let uid = home.metadata()?.uid();
        assert!(!linux_user(uid)?.0.is_empty());
        assert_eq!(verified_directory(&alias, uid)?.0, home.canonicalize()?);
        assert!(verified_directory(&alias, uid.wrapping_add(1)).is_err());
        assert!(!codex_marker(&home));
        fs::write(home.join("auth.json"), "invalid and never parsed")?;
        assert!(codex_marker(&home));
        assert!(verified_directory(&home.join("auth.json"), uid).is_err());
        let cli = root.path().join("claude");
        fs::write(&cli, "#!/bin/sh\nexec node.exe fixture")?;
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700))?;
        assert!(!native_executable(&cli, None));
        fs::write(&cli, "#!/usr/bin/env node\n")?;
        assert!(!native_executable(&cli, None));
        assert!(native_executable(&cli, Some(Path::new("/bin/sh"))));
        fs::write(&cli, b"MZ")?;
        assert!(!native_executable(&cli, None));
        Ok(())
    }
}
