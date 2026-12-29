use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Read,
    path::Path,
};

const MAX_AUTH_BYTES: u64 = 1024 * 1024;
const MAX_API_KEY_BYTES: usize = 8192;

pub(crate) struct AuthSnapshot {
    pub api_key: Option<String>,
    pub digest: Option<[u8; 32]>,
}

pub(crate) fn read_auth_snapshot(home: &Path) -> Result<AuthSnapshot, String> {
    let (snapshot, _) = read_auth_document(home)?;
    Ok(snapshot)
}

pub(crate) fn read_auth_document(home: &Path) -> Result<(AuthSnapshot, Value), String> {
    let missing = || {
        (
            AuthSnapshot {
                api_key: None,
                digest: None,
            },
            Value::Null,
        )
    };
    let home = home
        .canonicalize()
        .map_err(|_| "无法确认当前 Codex 账号凭据".to_owned())?;
    let path = home.join("auth.json");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(missing());
        }
        Err(_) => return Err("无法确认当前 Codex 账号凭据".into()),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_AUTH_BYTES {
        return Err("当前 Codex 账号凭据文件无效".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = match options.open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(missing());
        }
        Err(_) => return Err("无法确认当前 Codex 账号凭据".into()),
    };
    let opened_metadata = file
        .metadata()
        .map_err(|_| "当前 Codex 账号凭据文件无效".to_owned())?;
    if !opened_metadata.is_file()
        || opened_metadata.file_type().is_symlink()
        || opened_metadata.len() > MAX_AUTH_BYTES
    {
        return Err("当前 Codex 账号凭据文件无效".into());
    }
    let opened_path = bridge_platform::opened_file_path(&file)
        .map_err(|_| "无法确认当前 Codex 账号凭据".to_owned())?;
    if !same_path(&opened_path, &path) {
        return Err("当前 Codex 账号凭据文件已变化".into());
    }
    let mut bytes = Vec::with_capacity(opened_metadata.len() as usize);
    file.by_ref()
        .take(MAX_AUTH_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取当前 Codex 账号凭据".to_owned())?;
    if bytes.len() as u64 > MAX_AUTH_BYTES {
        return Err("当前 Codex 账号凭据文件过大".into());
    }
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "当前 Codex 账号凭据文件格式无效".to_owned())?;
    let api_key = value
        .get("OPENAI_API_KEY")
        .and_then(Value::as_str)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= MAX_API_KEY_BYTES
                && !value.chars().any(char::is_control)
        })
        .map(str::to_owned);
    Ok((
        AuthSnapshot {
            api_key,
            digest: Some(digest),
        },
        value,
    ))
}

fn same_path(actual: &Path, expected: &Path) -> bool {
    #[cfg(windows)]
    {
        actual
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        actual == expected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn auth_snapshot_rejects_symlinks_and_reports_only_a_digest() -> Result<()> {
        let root = tempfile::tempdir()?;
        let auth = root.path().join("auth.json");
        fs::write(&auth, br#"{"OPENAI_API_KEY":"fixture-secret"}"#)?;
        let snapshot = read_auth_snapshot(root.path()).unwrap();
        assert_eq!(snapshot.api_key.as_deref(), Some("fixture-secret"));
        assert!(snapshot.digest.is_some());

        let link_root = tempfile::tempdir()?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&auth, link_root.path().join("auth.json"))?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&auth, link_root.path().join("auth.json"))?;
        assert!(read_auth_snapshot(link_root.path()).is_err());
        Ok(())
    }
}
