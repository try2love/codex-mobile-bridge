use crate::{protect_zcode_login, unprotect_zcode_login};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

const FORMAT: &[u8; 10] = b"CMBZAUTH1\0";
const MAX_FILE_BYTES: usize = 128 * 1024;
const MAX_JWT_BYTES: usize = 16_384;
const MAX_NAME_BYTES: usize = 512;
const MAX_PLAINTEXT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZcodeLoginStatus {
    pub configured: bool,
    pub provider: Option<String>,
    pub name: Option<String>,
}

pub struct ZcodeLoginSecret {
    #[allow(dead_code)]
    jwt: Zeroizing<String>,
    provider: String,
    name: String,
}

pub struct ZcodeLoginWriteGuard {
    path: PathBuf,
    parent_identity: ObjectIdentity,
    target: Option<TargetSnapshot>,
}

impl ZcodeLoginWriteGuard {
    pub fn capture(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), "ZCode 登录资料路径必须是绝对路径");
        ensure!(path.file_name().is_some(), "ZCode 登录资料路径缺少文件名");
        let parent = open_parent_directory(path)?;
        let parent_identity = object_identity(&parent)?;
        let target = target_snapshot(path)?;
        verify_parent_identity(path, &parent_identity)?;
        Ok(Self {
            path: path.to_path_buf(),
            parent_identity,
            target,
        })
    }

    pub fn verify_current(&self, path: &Path) -> Result<()> {
        ensure!(path == self.path, "ZCode 登录资料目标与核验记录不匹配");
        let parent = open_parent_directory(path)?;
        ensure!(
            object_identity(&parent)? == self.parent_identity,
            "ZCode 登录资料目录身份已经变化"
        );
        ensure!(
            target_snapshot(path)? == self.target,
            "ZCode 登录资料已被其他操作修改"
        );
        verify_parent_identity(path, &self.parent_identity)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct ObjectIdentity {
    volume: u32,
    index: u64,
    created: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct FileIdentity {
    object: ObjectIdentity,
    len: u64,
    modified: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct TargetSnapshot {
    identity: FileIdentity,
    digest: [u8; 32],
}

impl ZcodeLoginSecret {
    pub fn with_jwt<T>(&self, callback: impl FnOnce(&str) -> T) -> T {
        callback(self.jwt.as_str())
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn status(&self) -> ZcodeLoginStatus {
        ZcodeLoginStatus {
            configured: true,
            provider: Some(self.provider.clone()),
            name: Some(self.name.clone()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLogin {
    version: u8,
    jwt: Zeroizing<String>,
    provider: String,
    name: String,
}

#[derive(Serialize)]
struct StoredLoginRef<'a> {
    version: u8,
    jwt: &'a str,
    provider: &'a str,
    name: &'a str,
}

pub fn save_zcode_login(path: &Path, jwt: &str, provider: &str, name: &str) -> Result<()> {
    let guard = ZcodeLoginWriteGuard::capture(path)?;
    save_zcode_login_guarded(path, &guard, jwt, provider, name)
}

pub fn save_zcode_login_guarded(
    path: &Path,
    guard: &ZcodeLoginWriteGuard,
    jwt: &str,
    provider: &str,
    name: &str,
) -> Result<()> {
    validate_jwt(jwt)?;
    validate_provider(provider)?;
    validate_name(name)?;
    guard.verify_current(path)?;

    let stored = StoredLoginRef {
        version: 1,
        jwt,
        provider,
        name,
    };
    let plaintext = Zeroizing::new(serde_json::to_vec(&stored)?);
    ensure!(
        plaintext.len() <= MAX_PLAINTEXT_BYTES,
        "ZCode 登录资料超过大小限制"
    );
    let protected = Zeroizing::new(protect_zcode_login(&plaintext)?);
    let total = FORMAT
        .len()
        .checked_add(protected.len())
        .context("ZCode 登录资料大小溢出")?;
    ensure!(total <= MAX_FILE_BYTES, "ZCode 登录资料超过大小限制");

    let mut file_bytes = Vec::with_capacity(total);
    file_bytes.extend_from_slice(FORMAT);
    file_bytes.extend_from_slice(&protected);
    atomic_write_private(path, guard, &file_bytes)
}

pub fn clear_zcode_login_guarded(path: &Path, guard: &ZcodeLoginWriteGuard) -> Result<bool> {
    ensure!(path == guard.path, "ZCode 登录资料目标与核验记录不匹配");
    let parent = open_parent_directory(path)?;
    ensure!(
        object_identity(&parent)? == guard.parent_identity,
        "ZCode 登录资料目录身份已经变化"
    );
    let Some(expected) = guard.target else {
        guard.verify_current(path)?;
        return Ok(false);
    };

    reject_target(path)?;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_READ, FileDispositionInfo,
            SetFileInformationByHandle,
        },
    };
    let mut options = OpenOptions::new();
    options
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    let file = options
        .open(path)
        .context("无法安全打开待清除的 ZCode 登录资料")?;
    let metadata = file.metadata().context("无法核验待清除的 ZCode 登录资料")?;
    ensure!(
        metadata.is_file() && !is_reparse(&metadata) && metadata.len() <= MAX_FILE_BYTES as u64,
        "拒绝变化中的 ZCode 登录资料"
    );
    let identity = file_identity(&file)?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    (&file)
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .context("无法核验待清除的 ZCode 登录资料内容")?;
    ensure!(bytes.len() <= MAX_FILE_BYTES, "ZCode 登录资料超过大小限制");
    let digest = Sha256::digest(&bytes).into();
    ensure!(
        expected == TargetSnapshot { identity, digest },
        "ZCode 登录资料已被其他操作修改"
    );
    verify_parent_identity(path, &guard.parent_identity)?;
    ensure!(
        file_identity(&file)? == identity,
        "ZCode 登录资料在删除期间发生变化"
    );

    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    let result = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    ensure!(result != 0, "无法按已核验文件身份清除 ZCode 登录资料");
    Ok(true)
}

pub fn read_zcode_login_status(path: &Path) -> Result<ZcodeLoginStatus> {
    ensure!(path.is_absolute(), "ZCode 登录资料路径必须是绝对路径");
    ensure_parent_directory(path)?;
    if matches!(
        fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    ) {
        return Ok(ZcodeLoginStatus {
            configured: false,
            provider: None,
            name: None,
        });
    }
    Ok(load_zcode_login(path)?.status())
}

pub fn with_zcode_login<T>(
    path: &Path,
    callback: impl FnOnce(&ZcodeLoginSecret) -> T,
) -> Result<T> {
    let secret = load_zcode_login(path)?;
    Ok(callback(&secret))
}

fn load_zcode_login(path: &Path) -> Result<ZcodeLoginSecret> {
    ensure!(path.is_absolute(), "ZCode 登录资料路径必须是绝对路径");
    let bytes = read_private_file(path)?;
    ensure!(
        bytes.len() > FORMAT.len() && bytes.starts_with(FORMAT),
        "ZCode 登录资料格式无法确认"
    );
    let encrypted = &bytes[FORMAT.len()..];
    let plaintext = unprotect_zcode_login(encrypted)?;
    ensure!(
        plaintext.len() <= MAX_PLAINTEXT_BYTES,
        "ZCode 登录资料超过大小限制"
    );
    let mut deserializer = serde_json::Deserializer::from_slice(&plaintext);
    let stored = StoredLogin::deserialize(&mut deserializer).context("ZCode 登录资料 JSON 无效")?;
    deserializer.end().context("ZCode 登录资料包含额外内容")?;
    ensure!(stored.version == 1, "ZCode 登录资料版本不受支持");
    validate_jwt(stored.jwt.as_str())?;
    validate_provider(&stored.provider)?;
    validate_name(&stored.name)?;
    Ok(ZcodeLoginSecret {
        jwt: stored.jwt,
        provider: stored.provider,
        name: stored.name,
    })
}

fn validate_jwt(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.len() <= MAX_JWT_BYTES
            && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)),
        "ZCode 登录 JWT 无效"
    );
    Ok(())
}

fn validate_provider(value: &str) -> Result<()> {
    ensure!(
        matches!(value, "zai" | "zai_cn" | "bigmodel"),
        "ZCode 登录 provider 无效"
    );
    Ok(())
}

fn validate_name(value: &str) -> Result<()> {
    ensure!(
        value.len() <= MAX_NAME_BYTES && !value.chars().any(char::is_control),
        "ZCode 登录名称无效"
    );
    Ok(())
}

fn atomic_write_private(path: &Path, guard: &ZcodeLoginWriteGuard, bytes: &[u8]) -> Result<()> {
    let parent_handle = open_parent_directory(path)?;
    ensure!(
        object_identity(&parent_handle)? == guard.parent_identity,
        "ZCode 登录资料目录身份已经变化"
    );
    guard.verify_current(path)?;
    let parent = path.parent().context("ZCode 登录资料目录缺失")?;

    let mut temporary = NamedTempFile::new_in(parent).context("无法创建 ZCode 登录临时文件")?;
    temporary
        .as_file_mut()
        .write_all(bytes)
        .context("无法写入 ZCode 登录资料")?;
    temporary
        .as_file()
        .sync_all()
        .context("无法同步 ZCode 登录资料")?;

    guard.verify_current(path)?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .context("无法原子替换 ZCode 登录资料")?;
    reject_target(path)?;
    verify_parent_identity(path, &guard.parent_identity)?;
    Ok(())
}

fn read_private_file(path: &Path) -> Result<Vec<u8>> {
    let parent_handle = open_parent_directory(path)?;
    let parent_identity = object_identity(&parent_handle)?;
    let (bytes, _) = read_private_file_with_identity(path)?;
    verify_parent_identity(path, &parent_identity)?;
    Ok(bytes)
}

fn target_snapshot(path: &Path) -> Result<Option<TargetSnapshot>> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("无法读取 ZCode 登录资料目标"),
    }
    let (bytes, identity) = read_private_file_with_identity(path)?;
    let bytes = Zeroizing::new(bytes);
    let digest = Sha256::digest(bytes.as_slice()).into();
    Ok(Some(TargetSnapshot { identity, digest }))
}

fn read_private_file_with_identity(path: &Path) -> Result<(Vec<u8>, FileIdentity)> {
    reject_target(path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    use std::os::windows::fs::OpenOptionsExt;
    options
        .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
        .custom_flags(
            windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT
                | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
        );
    let file = options.open(path).context("无法打开 ZCode 登录资料")?;
    let opened = file.metadata().context("无法核验 ZCode 登录资料")?;
    ensure!(
        opened.is_file() && !is_reparse(&opened) && opened.len() <= MAX_FILE_BYTES as u64,
        "拒绝变化中的 ZCode 登录资料"
    );
    let identity = file_identity(&file)?;
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    (&file)
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .context("无法读取 ZCode 登录资料")?;
    ensure!(bytes.len() <= MAX_FILE_BYTES, "ZCode 登录资料超过大小限制");
    reject_target(path)?;
    let after = options.open(path).context("ZCode 登录资料已消失")?;
    let after_metadata = after.metadata()?;
    ensure!(
        after_metadata.is_file()
            && !is_reparse(&after_metadata)
            && file_identity(&after)? == identity
            && file_identity(&file)? == identity,
        "ZCode 登录资料在读取期间发生变化"
    );
    Ok((bytes, identity))
}

fn ensure_parent_directory(path: &Path) -> Result<&Path> {
    let parent = path.parent().context("ZCode 登录资料目录缺失")?;
    for ancestor in parent.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).context("无法读取 ZCode 登录资料目录")?;
        ensure!(
            metadata.is_dir() && !is_reparse(&metadata),
            "拒绝链接或非普通 ZCode 登录资料目录"
        );
    }
    Ok(parent)
}

fn open_parent_directory(path: &Path) -> Result<File> {
    let parent = ensure_parent_directory(path)?;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(parent)
        .context("无法打开 ZCode 登录资料目录")?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_dir() && !is_reparse(&metadata),
        "拒绝链接或非普通 ZCode 登录资料目录"
    );
    Ok(file)
}

fn verify_parent_identity(path: &Path, identity: &ObjectIdentity) -> Result<()> {
    let parent = open_parent_directory(path)?;
    ensure!(
        object_identity(&parent)? == *identity,
        "ZCode 登录资料目录身份已经变化"
    );
    Ok(())
}

fn file_identity(file: &File) -> Result<FileIdentity> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && !is_reparse(&metadata),
        "拒绝链接或非普通 ZCode 登录资料"
    );
    Ok(FileIdentity {
        object: object_identity(file)?,
        len: metadata.len(),
        modified: metadata.last_write_time(),
    })
}

fn object_identity(file: &File) -> Result<ObjectIdentity> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
    };
    let metadata = file.metadata()?;
    ensure!(!is_reparse(&metadata), "拒绝链接或 reparse 文件");
    let mut information = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
    ensure!(
        unsafe {
            GetFileInformationByHandle(file.as_raw_handle() as HANDLE, information.as_mut_ptr())
        } != 0,
        "无法核验 Windows 文件身份"
    );
    let information = unsafe { information.assume_init() };
    let index =
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
    ensure!(index != 0, "无法核验 Windows 文件身份");
    Ok(ObjectIdentity {
        volume: information.dwVolumeSerialNumber,
        index,
        created: metadata.creation_time(),
    })
}

fn reject_target(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !is_reparse(&metadata),
                "拒绝链接或非普通 ZCode 登录资料"
            );
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("无法读取 ZCode 登录资料目标"),
    }
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
        || metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn path() -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempdir().unwrap();
        let path = directory.path().join("zcode-official-auth.dpapi");
        (directory, path)
    }

    fn encrypted_json(value: &str) -> Vec<u8> {
        let protected = protect_zcode_login(value.as_bytes()).unwrap();
        let mut bytes = FORMAT.to_vec();
        bytes.extend_from_slice(&protected);
        bytes
    }

    #[test]
    fn saves_and_reads_status_without_projecting_jwt() {
        let (_directory, path) = path();
        assert_eq!(
            read_zcode_login_status(&path).unwrap(),
            ZcodeLoginStatus {
                configured: false,
                provider: None,
                name: None,
            }
        );
        save_zcode_login(&path, "fixture.jwt-token", "zai_cn", "Synthetic User").unwrap();
        let status = read_zcode_login_status(&path).unwrap();
        assert_eq!(
            status,
            ZcodeLoginStatus {
                configured: true,
                provider: Some("zai_cn".into()),
                name: Some("Synthetic User".into()),
            }
        );
        let serialized = serde_json::to_string(&status).unwrap();
        assert!(!serialized.contains("fixture.jwt-token"));
        assert!(
            !std::fs::read(&path)
                .unwrap()
                .windows("fixture.jwt-token".len())
                .any(|window| window == b"fixture.jwt-token")
        );
        let secret = load_zcode_login(&path).unwrap();
        let copied = secret.with_jwt(str::to_owned);
        assert_eq!(copied, "fixture.jwt-token");
        assert!(
            !serde_json::to_string(&status)
                .unwrap()
                .contains("fixture.jwt-token")
        );
        assert!(!format!("{status:?}").contains("fixture.jwt-token"));
    }

    #[test]
    fn closure_loader_exposes_only_safe_identity_fields_to_the_caller() {
        let (_directory, path) = path();
        save_zcode_login(&path, "fixture.jwt-token", "zai", "Synthetic User").unwrap();
        let identity = with_zcode_login(&path, |secret| {
            (secret.provider().to_owned(), secret.name().to_owned())
        })
        .unwrap();
        assert_eq!(identity, ("zai".to_owned(), "Synthetic User".to_owned()));
    }

    #[test]
    fn overwrites_only_a_regular_target_and_rejects_symlinks() {
        let (_directory, path) = path();
        save_zcode_login(&path, "first.jwt", "zai", "First").unwrap();
        save_zcode_login(&path, "second.jwt", "bigmodel", "Second").unwrap();
        assert_eq!(
            read_zcode_login_status(&path).unwrap().provider.as_deref(),
            Some("bigmodel")
        );

        let outside = path.with_extension("outside");
        std::fs::write(&outside, b"outside").unwrap();
        std::fs::remove_file(&path).unwrap();
        if std::os::windows::fs::symlink_file(&outside, &path).is_ok() {
            assert!(save_zcode_login(&path, "third.jwt", "zai", "Third").is_err());
            assert!(read_zcode_login_status(&path).is_err());
        }
    }

    #[test]
    fn guarded_publish_accepts_an_unchanged_missing_or_existing_target() {
        let (_directory, missing_path) = path();
        let missing = ZcodeLoginWriteGuard::capture(&missing_path).unwrap();
        missing.verify_current(&missing_path).unwrap();
        save_zcode_login_guarded(&missing_path, &missing, "first.jwt", "zai", "First").unwrap();
        assert!(missing.verify_current(&missing_path).is_err());
        assert_eq!(
            with_zcode_login(&missing_path, |secret| secret.with_jwt(str::to_owned)).unwrap(),
            "first.jwt"
        );

        let existing = ZcodeLoginWriteGuard::capture(&missing_path).unwrap();
        existing.verify_current(&missing_path).unwrap();
        save_zcode_login_guarded(&missing_path, &existing, "second.jwt", "bigmodel", "Second")
            .unwrap();
        assert_eq!(
            with_zcode_login(&missing_path, |secret| secret.with_jwt(str::to_owned)).unwrap(),
            "second.jwt"
        );
    }

    #[test]
    fn stale_guard_rejects_changed_file_without_modifying_the_newer_value() {
        let (_directory, path) = path();
        save_zcode_login(&path, "original.jwt", "zai", "Original").unwrap();
        let guard = ZcodeLoginWriteGuard::capture(&path).unwrap();

        save_zcode_login(&path, "external.jwt", "bigmodel", "External").unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(save_zcode_login_guarded(&path, &guard, "late.jwt", "zai", "Late").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            with_zcode_login(&path, |secret| secret.with_jwt(str::to_owned)).unwrap(),
            "external.jwt"
        );
    }

    #[test]
    fn guard_verifies_ordinary_configuration_without_decrypting_or_requiring_login_format() {
        let (_directory, path) = path();
        std::fs::write(&path, br#"{"link":"https://zcode.z.ai/remote/v4"}"#).unwrap();
        let guard = ZcodeLoginWriteGuard::capture(&path).unwrap();
        guard.verify_current(&path).unwrap();

        std::fs::write(&path, br#"{"link":"https://zcode.z.ai/remote/v4?sid=new"}"#).unwrap();
        assert!(guard.verify_current(&path).is_err());
    }

    #[test]
    fn rejects_a_replaced_parent_directory_after_capture() {
        let root = tempdir().unwrap();
        let parent = root.path().join("profile");
        std::fs::create_dir(&parent).unwrap();
        let path = parent.join("zcode-official-auth.dpapi");
        let guard = ZcodeLoginWriteGuard::capture(&path).unwrap();

        let moved = root.path().join("previous-profile");
        std::fs::rename(&parent, &moved).unwrap();
        std::fs::create_dir(&parent).unwrap();
        assert!(guard.verify_current(&path).is_err());
        assert!(save_zcode_login_guarded(&path, &guard, "late.jwt", "zai", "Late").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn guarded_capture_and_verification_reject_linked_parent_or_file() {
        use std::os::windows::fs::{symlink_dir, symlink_file};

        let root = tempdir().unwrap();
        let target_parent = root.path().join("target-profile");
        std::fs::create_dir(&target_parent).unwrap();
        let link_parent = root.path().join("linked-profile");
        if symlink_dir(&target_parent, &link_parent).is_ok() {
            assert!(ZcodeLoginWriteGuard::capture(&link_parent.join("login.dpapi")).is_err());
        }

        let path = target_parent.join("login.dpapi");
        let outside = root.path().join("outside.dpapi");
        std::fs::write(&outside, b"outside-file").unwrap();
        if symlink_file(&outside, &path).is_ok() {
            assert!(ZcodeLoginWriteGuard::capture(&path).is_err());
        }
    }

    #[test]
    fn guarded_clear_deletes_only_the_captured_login_file() {
        let (_directory, path) = path();
        save_zcode_login(&path, "fixture.jwt", "zai", "Fixture").unwrap();
        let guard = ZcodeLoginWriteGuard::capture(&path).unwrap();

        assert!(clear_zcode_login_guarded(&path, &guard).unwrap());
        assert!(!path.exists());
        assert!(!read_zcode_login_status(&path).unwrap().configured);

        let absent = ZcodeLoginWriteGuard::capture(&path).unwrap();
        assert!(!clear_zcode_login_guarded(&path, &absent).unwrap());
    }

    #[test]
    fn guarded_clear_rejects_newer_file_and_preserves_its_contents() {
        let (_directory, path) = path();
        save_zcode_login(&path, "original.jwt", "zai", "Original").unwrap();
        let stale = ZcodeLoginWriteGuard::capture(&path).unwrap();
        save_zcode_login(&path, "external.jwt", "bigmodel", "External").unwrap();
        let before = std::fs::read(&path).unwrap();

        assert!(clear_zcode_login_guarded(&path, &stale).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            with_zcode_login(&path, |secret| secret.with_jwt(str::to_owned)).unwrap(),
            "external.jwt"
        );
    }

    #[test]
    fn guarded_clear_rejects_a_file_created_after_an_absent_snapshot() {
        let (_directory, path) = path();
        let absent = ZcodeLoginWriteGuard::capture(&path).unwrap();
        save_zcode_login(&path, "newer.jwt", "zai_cn", "Newer").unwrap();

        assert!(clear_zcode_login_guarded(&path, &absent).is_err());
        assert_eq!(
            with_zcode_login(&path, |secret| secret.with_jwt(str::to_owned)).unwrap(),
            "newer.jwt"
        );
    }

    #[test]
    fn rejects_malformed_provider_size_truncation_tampering_and_unknown_fields() {
        let (_directory, path) = path();
        assert!(save_zcode_login(&path, &"x".repeat(MAX_JWT_BYTES + 1), "zai", "Name").is_err());
        assert!(save_zcode_login(&path, "jwt", "unknown", "Name").is_err());
        assert!(save_zcode_login(&path, "jwt\n", "zai", "Name").is_err());
        assert!(save_zcode_login(&path, "jwt", "zai", &"n".repeat(MAX_NAME_BYTES + 1)).is_err());

        std::fs::write(&path, FORMAT).unwrap();
        assert!(read_zcode_login_status(&path).is_err());
        std::fs::write(&path, vec![0_u8; MAX_FILE_BYTES + 1]).unwrap();
        assert!(read_zcode_login_status(&path).is_err());

        std::fs::write(
            &path,
            encrypted_json(r#"{"version":1,"jwt":"fixture.jwt","provider":"zai","name":"Fixture","extra":true}"#),
        )
        .unwrap();
        assert!(read_zcode_login_status(&path).is_err());

        save_zcode_login(&path, "fixture.jwt", "zai", "Fixture").unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::File::create(&path)
            .unwrap()
            .write_all(&bytes)
            .unwrap();
        assert!(read_zcode_login_status(&path).is_err());
    }
}
