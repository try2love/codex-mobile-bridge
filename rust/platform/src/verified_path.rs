use crate::{
    LocalDirectoryIdentity, inspect_local_directory, open_readonly_file_nofollow, opened_file_path,
};
use anyhow::{Context, Result, bail, ensure};
#[cfg(windows)]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::path::{Component, PathBuf};
use std::{
    fs::{self, File, Metadata},
    io::Read,
    path::Path,
    time::SystemTime,
};

pub fn directory_identity(path: &Path) -> Result<LocalDirectoryIdentity> {
    #[cfg(windows)]
    {
        windows_directory_identity(path)
    }
    #[cfg(unix)]
    {
        crate::secure_fs::open_absolute_directory_nofollow(path)?;
        Ok(inspect_local_directory(path)?)
    }
}

#[cfg(windows)]
pub fn windows_directory_identity(path: &Path) -> Result<LocalDirectoryIdentity> {
    let raw = path.to_str().context("Windows 目录路径不是 UTF-8")?;
    ensure!(
        !raw.split(['/', '\\'])
            .any(|component| matches!(component, "." | "..")),
        "Windows 目录路径必须规范化"
    );
    let mut value = raw.replace('/', "\\");
    if value.starts_with("\\\\?\\UNC\\")
        || value.starts_with("\\\\.\\")
        || value.starts_with("\\??\\")
    {
        bail!("Windows 目录路径必须是本机盘符路径");
    }
    if value.starts_with("\\\\?\\") {
        value = value[4..].to_owned();
    }
    while value.len() > 3 && value.ends_with('\\') {
        value.pop();
    }
    let normalized = PathBuf::from(value);
    ensure!(normalized.is_absolute(), "Windows 目录路径必须是绝对路径");

    let mut current = PathBuf::new();
    let mut checked = Vec::<(PathBuf, LocalDirectoryIdentity)>::new();
    for component in normalized.components() {
        match component {
            Component::Prefix(_) => current.push(component.as_os_str()),
            Component::RootDir => {
                current.push(component.as_os_str());
                let identity = inspect_local_directory(&current)?;
                checked.push((current.clone(), identity));
            }
            Component::Normal(name) => {
                current.push(name);
                let identity = inspect_local_directory(&current)?;
                checked.push((current.clone(), identity));
            }
            Component::CurDir | Component::ParentDir => {
                bail!("Windows 目录路径必须规范化");
            }
        }
    }
    let identity = checked
        .last()
        .map(|(_, identity)| identity.clone())
        .context("Windows 目录路径缺少有效分量")?;
    for (component_path, expected) in checked {
        let current = inspect_local_directory(&component_path)?;
        ensure!(
            current == expected,
            "Windows 目录路径在逐段核验期间发生变化"
        );
    }
    Ok(identity)
}

pub fn directory_metadata(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn read_verified_file(
    path: &Path,
    expected_parent: Option<&LocalDirectoryIdentity>,
    limit: u64,
    label: &str,
) -> Result<Option<Vec<u8>>> {
    let parent = path
        .parent()
        .with_context(|| format!("{label}父目录缺失"))?;
    #[cfg(windows)]
    let parent_identity =
        windows_directory_identity(parent).with_context(|| format!("无法核验{label}父目录"))?;
    #[cfg(not(windows))]
    let parent_identity =
        inspect_local_directory(parent).with_context(|| format!("无法核验{label}父目录"))?;
    if let Some(expected_parent) = expected_parent {
        ensure!(
            parent_identity == *expected_parent,
            "{label}父目录身份已经变化"
        );
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_file() && !is_reparse(&metadata),
        "拒绝链接或非普通{label}"
    );
    ensure!(metadata.len() <= limit, "{label}超过大小限制");
    let before = file_identity(path, &metadata)?;
    let file = open_readonly_file_nofollow(path).with_context(|| format!("无法打开{label}"))?;
    let opened_path = opened_file_path(&file).with_context(|| format!("无法核验{label}路径"))?;
    let opened_parent = opened_path
        .parent()
        .with_context(|| format!("{label}打开路径缺少父目录"))?;
    #[cfg(windows)]
    let opened_parent_identity = windows_directory_identity(opened_parent)
        .with_context(|| format!("无法核验{label}已打开父目录"))?;
    #[cfg(not(windows))]
    let opened_parent_identity = inspect_local_directory(opened_parent)
        .with_context(|| format!("无法核验{label}已打开父目录"))?;
    ensure!(
        opened_parent_identity == parent_identity,
        "{label}打开时父目录身份发生变化"
    );
    let opened = file
        .metadata()
        .with_context(|| format!("无法核验{label}"))?;
    ensure!(
        opened.is_file() && !is_reparse(&opened) && opened.len() <= limit,
        "拒绝变化中的{label}"
    );
    ensure!(
        file_identity_from_handle(&file, &opened)? == before,
        "{label}在打开期间发生变化"
    );
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("无法读取{label}"))?;
    ensure!(bytes.len() as u64 <= limit, "{label}超过大小限制");
    let after = fs::symlink_metadata(path).with_context(|| format!("{label}已消失"))?;
    ensure!(
        after.is_file() && !is_reparse(&after) && file_identity(path, &after)? == before,
        "{label}在读取期间发生变化"
    );
    #[cfg(windows)]
    let parent_after =
        windows_directory_identity(parent).with_context(|| format!("{label}父目录已消失"))?;
    #[cfg(not(windows))]
    let parent_after =
        inspect_local_directory(parent).with_context(|| format!("{label}父目录已消失"))?;
    ensure!(
        parent_after == parent_identity,
        "{label}父目录在读取期间发生变化"
    );
    Ok(Some(bytes))
}

pub fn is_reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink()
            || metadata.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(windows, derive(serde::Serialize))]
pub struct FileIdentity {
    pub links: u64,
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(windows)]
    volume: u32,
    #[cfg(windows)]
    index: u64,
}

pub fn file_identity(path: &Path, metadata: &Metadata) -> Result<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = path;
        return Ok(FileIdentity {
            links: metadata.nlink(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        });
    }
    #[cfg(windows)]
    {
        let mut options = OpenOptions::new();
        options.read(true);
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(
            windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT
                | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
        );
        let file = options.open(path)?;
        return file_identity_from_handle(&file, metadata);
    }
    #[allow(unreachable_code)]
    {
        let _ = metadata;
        bail!("当前平台不支持文件身份核验")
    }
}

pub fn file_identity_from_handle(file: &File, metadata: &Metadata) -> Result<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = file;
        return Ok(FileIdentity {
            links: metadata.nlink(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        });
    }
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
            "无法核验 Windows 文件身份"
        );
        let information = unsafe { information.assume_init() };
        let index =
            (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
        ensure!(index != 0, "无法核验 Windows 文件身份");
        return Ok(FileIdentity {
            links: information.nNumberOfLinks.into(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
            volume: information.dwVolumeSerialNumber,
            index,
        });
    }
    #[allow(unreachable_code)]
    {
        let _ = (file, metadata);
        bail!("当前平台不支持文件身份核验")
    }
}
