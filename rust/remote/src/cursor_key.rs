use anyhow::{Context, Result, ensure};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub fn load_or_create() -> Result<[u8; 32]> {
    let (home, cache) = helper_cache_paths()?;
    ensure_directory(&home)?;
    ensure_directory(&home.join(".cache"))?;
    ensure_directory(&home.join(".cache/codex-mobile-bridge"))?;
    ensure_directory(&cache)?;
    let key_directory = cache.join("history");
    ensure_directory(&key_directory)?;
    set_private_directory(&key_directory)?;
    let key_path = key_directory.join("cursor.key");
    if key_path.exists() {
        return read_key(&key_path);
    }
    create_key(&key_path)
}

pub fn helper_state_dir() -> Result<PathBuf> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("missing target user home")?;
    ensure!(home.is_absolute(), "invalid target user home");
    ensure_directory(&home)?;
    let local = home.join(".local");
    ensure_directory(&local)?;
    verify_state_parent(&local)?;
    let state = local.join("state");
    ensure_directory(&state)?;
    verify_state_parent(&state)?;
    let directory = write_receipt_directory(&state);
    ensure_directory(&directory)?;
    verify_directory_owner(&directory)?;
    set_private_directory(&directory)?;
    verify_private_directory(&directory)?;
    Ok(directory)
}

pub(crate) fn write_receipt_directory(state: &Path) -> PathBuf {
    state.join("codex-mobile-bridge")
}

fn helper_cache_paths() -> Result<(PathBuf, PathBuf)> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .context("missing target user home")?;
    let cache = env::var_os("BRIDGE_HELPER_CACHE")
        .map(PathBuf::from)
        .context("missing helper cache directory")?;
    ensure!(
        home.is_absolute() && cache.is_absolute(),
        "invalid helper cache path"
    );
    ensure!(
        cache.parent() == Some(home.join(".cache/codex-mobile-bridge").as_path()),
        "helper cache outside target user cache"
    );
    let cache_identity = cache
        .file_name()
        .and_then(|name| name.to_str())
        .context("invalid helper cache identity")?;
    parse_cache_identity(cache_identity, env!("CARGO_PKG_VERSION"))?;
    Ok((home, cache))
}

fn parse_cache_identity<'a>(identity: &'a str, version: &str) -> Result<&'a str> {
    let prefix = format!("{version}-");
    let digest = identity
        .strip_prefix(&prefix)
        .context("helper cache version does not match this binary")?;
    ensure!(
        digest.len() == 64
            && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            && digest.bytes().all(|byte| !byte.is_ascii_uppercase()),
        "invalid helper cache digest"
    );
    Ok(digest)
}

fn ensure_directory(path: &Path) -> Result<()> {
    if !path.exists() {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "helper cache path is not a directory"
    );
    Ok(())
}

fn set_private_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn verify_state_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() },
            "helper state parent has an unexpected owner"
        );
        ensure!(
            metadata.mode() & 0o022 == 0,
            "helper state parent is writable by another user"
        );
    }
    let _ = path;
    Ok(())
}

fn verify_directory_owner(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() },
            "helper state directory has an unexpected owner"
        );
    }
    let _ = path;
    Ok(())
}

fn verify_private_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.mode() & 0o077 == 0,
            "helper state directory is not private"
        );
    }
    let _ = path;
    Ok(())
}

fn read_key(path: &Path) -> Result<[u8; 32]> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() == 32,
        "invalid history cursor key file"
    );
    #[cfg(unix)]
    ensure!(
        metadata.permissions().mode() & 0o077 == 0,
        "history cursor key file is not private"
    );
    let mut key = [0; 32];
    File::open(path)?.read_exact(&mut key)?;
    Ok(key)
}

fn create_key(path: &Path) -> Result<[u8; 32]> {
    let directory = path.parent().context("missing cursor key directory")?;
    let temporary = directory.join(format!(".cursor.{}.tmp", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let result = (|| -> Result<[u8; 32]> {
        let mut file = options.open(&temporary)?;
        let mut key = [0; 32];
        key[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        file.write_all(&key)?;
        file.sync_all()?;
        drop(file);
        match fs::hard_link(&temporary, path) {
            Ok(()) => Ok(key),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => read_key(path),
            Err(error) => Err(error.into()),
        }
    })();
    let _ = fs::remove_file(&temporary);
    if result.is_err() && path.exists() {
        return read_key(path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_cache_identity_binds_the_protocol_version_and_digest() -> Result<()> {
        let digest = "a".repeat(64);
        assert_eq!(
            parse_cache_identity(&format!("0.1.0-{digest}"), "0.1.0")?,
            digest
        );
        for identity in [
            digest.clone(),
            format!("0.2.0-{digest}"),
            format!("0.1.0-{}", "A".repeat(64)),
            "0.1.0-not-a-digest".into(),
        ] {
            assert!(parse_cache_identity(&identity, "0.1.0").is_err());
        }
        Ok(())
    }

    #[test]
    fn write_receipt_directory_is_outside_versioned_helper_caches() {
        let state = Path::new("/home/user/.local/state");
        let receipts = write_receipt_directory(state);
        for cache in [
            "/home/user/.cache/codex-mobile-bridge/0.1.0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "/home/user/.cache/codex-mobile-bridge/0.2.0-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ] {
            assert!(!receipts.starts_with(cache));
        }
        assert_eq!(receipts, state.join("codex-mobile-bridge"));
    }
}
