use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    path::Path,
};

impl crate::WslProfile {
    pub fn check_legacy_operations(&self, legacy: &Path) -> Result<()> {
        use anyhow::Context;
        let key = self.id.strip_prefix("wsl:").context("WSL 入口无效")?;
        ensure!(key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()));
        let entries = legacy.join("codex-entries");
        let target = entries.join(key);
        let Some(parent) = directory_identity(&entries)? else {
            return Ok(());
        };
        let Some(identity) = directory_identity(&target)? else {
            return Ok(());
        };
        for name in ["account-restart.json", "operations.json"] {
            let Some(bytes) = read_registration_file(&target.join(name), 4 * 1024 * 1024)? else {
                continue;
            };
            let data: serde_json::Value = serde_json::from_slice(&bytes)?;
            let object = data.as_object().context("WSL 操作记录无效")?;
            if name == "operations.json" {
                for item in object.values() {
                    let status = item["result"]["status"]
                        .as_str()
                        .context("WSL 回执状态缺失")?;
                    ensure!(
                        !matches!(status, "pending" | "unknown" | "queued"),
                        "WSL 存在待确认操作"
                    );
                }
            } else {
                ensure!(
                    matches!(data["phase"].as_str(), Some("completed" | "restored")),
                    "请先完成原 WSL 共享服务恢复"
                );
            }
        }
        verify_directory(&target, identity)?;
        verify_directory(&entries, parent)
    }
}

pub(super) fn read_registration_entries<T: serde::de::DeserializeOwned>(
    directory: &Path,
    limit: u64,
) -> Result<Vec<T>> {
    read_named_entries(directory, "entries.json", limit)
}

pub(super) fn read_named_entries<T: serde::de::DeserializeOwned>(
    directory: &Path,
    filename: &str,
    limit: u64,
) -> Result<Vec<T>> {
    let Some(identity) = directory_identity(directory)? else {
        return Ok(Vec::new());
    };
    let bytes = read_registration_file(&directory.join(filename), limit)?;
    verify_directory(directory, identity)?;
    let Some(bytes) = bytes else {
        return Ok(Vec::new());
    };
    #[derive(Deserialize)]
    struct Records<T> {
        version: u64,
        entries: Vec<T>,
    }
    let records: Records<T> = serde_json::from_slice(&bytes).context("旧客户端入口登记格式无效")?;
    ensure!(records.version == 1, "不支持的旧客户端入口登记版本");
    Ok(records.entries)
}

pub(super) fn read_registration_file(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    read_verified_file(path, limit, |_| Ok(()))
}

pub(super) fn read_private_file(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    read_verified_file(path, limit, |file| {
        let metadata = file.metadata()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0,
                "账号档案必须仅对当前用户开放"
            );
            ensure!(metadata.nlink() == 1, "拒绝多重链接账号档案");
        }
        #[cfg(windows)]
        ensure!(
            legacy_handle_identity(file, &metadata)?.links == 1,
            "拒绝多重链接账号档案"
        );
        Ok(())
    })
}

fn read_verified_file(
    path: &Path,
    limit: u64,
    verify: impl FnOnce(&File) -> Result<()>,
) -> Result<Option<Vec<u8>>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("无法读取客户端登记文件元数据"),
    };
    ensure!(
        metadata.is_file() && !is_reparse(&metadata),
        "拒绝链接或非普通客户端登记文件"
    );
    ensure!(metadata.len() <= limit, "客户端登记文件超过安全上限");
    let before = legacy_path_identity(path, &metadata)?;
    ensure!(before.has_native_id(), "无法核验客户端登记文件身份");
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(
            windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT
                | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
        );
    }
    let file = options.open(path).context("无法打开客户端登记文件")?;
    let opened = file.metadata().context("无法核验客户端登记文件")?;
    ensure!(
        opened.is_file()
            && !is_reparse(&opened)
            && opened.len() <= limit
            && legacy_handle_identity(&file, &opened)? == before,
        "客户端登记文件在打开期间发生变化"
    );
    verify(&file)?;
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .context("无法读取客户端登记文件")?;
    ensure!(bytes.len() as u64 <= limit, "客户端登记文件超过安全上限");
    let after = fs::symlink_metadata(path).context("客户端登记文件已消失")?;
    ensure!(
        after.is_file() && !is_reparse(&after) && legacy_path_identity(path, &after)? == before,
        "客户端登记文件在读取期间发生变化"
    );
    Ok(Some(bytes))
}

pub(super) fn directory_identity(path: &Path) -> Result<Option<LegacyFileIdentity>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("无法读取客户端登记目录元数据"),
    };
    ensure!(
        metadata.is_dir() && !is_reparse(&metadata),
        "拒绝链接或非普通客户端登记目录"
    );
    let identity = legacy_path_identity(path, &metadata)?;
    ensure!(identity.has_native_id(), "无法核验客户端登记目录身份");
    Ok(Some(identity))
}

pub(super) fn verify_directory(path: &Path, expected: LegacyFileIdentity) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context("客户端登记目录已消失")?;
    ensure!(
        metadata.is_dir()
            && !is_reparse(&metadata)
            && legacy_path_identity(path, &metadata)? == expected,
        "客户端登记目录在读取期间发生变化"
    );
    Ok(())
}

// Creating a lock, subdirectory or atomic replacement changes the directory's size and mtime.
// Verify its native identity across writes and return a fresh snapshot for subsequent reads.
pub(super) fn verify_directory_after_write(
    path: &Path,
    expected: LegacyFileIdentity,
) -> Result<LegacyFileIdentity> {
    let current = directory_identity(path)?.context("客户端登记目录已消失")?;
    let updated = LegacyFileIdentity {
        len: current.len,
        modified: current.modified,
        ..expected
    };
    ensure!(current == updated, "客户端登记目录在写入期间被替换");
    Ok(current)
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x0000_0400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct LegacyFileIdentity {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(windows)]
    volume: u32,
    #[cfg(windows)]
    links: u32,
    #[cfg(windows)]
    index: u64,
    #[cfg(not(any(unix, windows)))]
    stable: bool,
}

impl LegacyFileIdentity {
    fn has_native_id(&self) -> bool {
        #[cfg(unix)]
        {
            true
        }
        #[cfg(windows)]
        {
            self.index != 0
        }
        #[cfg(not(any(unix, windows)))]
        {
            self.stable
        }
    }
}

#[cfg(any(unix, not(windows)))]
fn legacy_file_identity(metadata: &fs::Metadata) -> LegacyFileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        LegacyFileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        LegacyFileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            stable: false,
        }
    }
}

#[cfg(windows)]
fn legacy_path_identity(path: &Path, metadata: &fs::Metadata) -> Result<LegacyFileIdentity> {
    use std::os::windows::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options.read(true).custom_flags(
        windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT
            | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
    );
    let file = options
        .open(path)
        .context("无法打开客户端登记路径进行身份核验")?;
    let opened = file.metadata().context("无法读取客户端登记句柄元数据")?;
    ensure!(
        !is_reparse(&opened)
            && opened.is_file() == metadata.is_file()
            && opened.is_dir() == metadata.is_dir(),
        "客户端登记路径在身份核验期间发生变化"
    );
    legacy_handle_identity(&file, &opened)
}

#[cfg(unix)]
fn legacy_path_identity(_path: &Path, metadata: &fs::Metadata) -> Result<LegacyFileIdentity> {
    Ok(legacy_file_identity(metadata))
}

#[cfg(not(any(unix, windows)))]
fn legacy_path_identity(_path: &Path, metadata: &fs::Metadata) -> Result<LegacyFileIdentity> {
    Ok(legacy_file_identity(metadata))
}

fn legacy_handle_identity(file: &File, metadata: &fs::Metadata) -> Result<LegacyFileIdentity> {
    #[cfg(windows)]
    {
        use std::mem::MaybeUninit;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
        };
        let mut information = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
        ensure!(
            unsafe {
                GetFileInformationByHandle(file.as_raw_handle() as HANDLE, information.as_mut_ptr())
            } != 0,
            "无法核验客户端登记 Windows 文件身份"
        );
        let information = unsafe { information.assume_init() };
        Ok(LegacyFileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            volume: information.dwVolumeSerialNumber,
            links: information.nNumberOfLinks,
            index: (u64::from(information.nFileIndexHigh) << 32)
                | u64::from(information.nFileIndexLow),
        })
    }
    #[cfg(unix)]
    {
        let _ = file;
        Ok(legacy_file_identity(metadata))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(legacy_file_identity(metadata))
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn legacy_windows_path_identity_uses_stable_handle_metadata() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("entries.json");
        fs::write(&path, br#"{"version":1,"entries":[]}"#)?;

        let before_metadata = fs::symlink_metadata(&path)?;
        let before = legacy_path_identity(&path, &before_metadata)?;
        assert!(before.has_native_id());
        let file = File::open(&path)?;
        let opened = file.metadata()?;
        assert_eq!(legacy_handle_identity(&file, &opened)?, before);
        drop(file);

        let old_path = root.path().join("entries.old.json");
        fs::rename(&path, old_path)?;
        fs::write(&path, br#"{"version":1,"entries":[]}"#)?;
        let after_metadata = fs::symlink_metadata(&path)?;
        let after = legacy_path_identity(&path, &after_metadata)?;
        assert_ne!(after, before);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn legacy_windows_path_identity_can_open_directories_without_following_reparse_points()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let metadata = fs::symlink_metadata(root.path())?;
        let identity = legacy_path_identity(root.path(), &metadata)?;
        assert!(identity.has_native_id());
        assert!(metadata.is_dir());
        Ok(())
    }
}
