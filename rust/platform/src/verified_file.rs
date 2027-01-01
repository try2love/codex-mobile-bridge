use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
pub fn open_readonly_file_nofollow(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file path must be absolute",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "file parent is missing"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "file name is missing"))?;
    let directory = crate::secure_fs::open_absolute_directory_nofollow(parent)?;
    crate::secure_fs::open_readonly_file_nofollow_at(&directory, name)
}

#[cfg(windows)]
pub fn open_readonly_file_nofollow(path: &Path) -> io::Result<File> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    if !path.is_absolute() || path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file path must be absolute and include a file name",
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    options.custom_flags(
        windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT
            | windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS,
    );
    options.open(path)
}

#[cfg(not(any(unix, windows)))]
pub fn open_readonly_file_nofollow(_path: &Path) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no-follow file opening is unsupported on this platform",
    ))
}

#[cfg(target_os = "linux")]
pub fn opened_file_path(file: &File) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;

    std::fs::canonicalize(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(target_os = "macos")]
pub fn opened_file_path(file: &File) -> io::Result<PathBuf> {
    use std::{ffi::OsString, os::fd::AsRawFd, os::unix::ffi::OsStringExt};

    let mut buffer = [0u8; libc::PATH_MAX as usize];
    let result = unsafe {
        libc::fcntl(
            file.as_raw_fd(),
            libc::F_GETPATH,
            buffer.as_mut_ptr().cast::<libc::c_char>(),
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    let end = buffer.iter().position(|byte| *byte == 0).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Opened file path is not terminated",
        )
    })?;
    Ok(PathBuf::from(OsString::from_vec(buffer[..end].to_vec())))
}

#[cfg(windows)]
pub fn opened_file_path(file: &File) -> io::Result<PathBuf> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };

    let mut buffer = vec![0u16; 32_768];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    };
    if length == 0 || length as usize >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    let path = String::from_utf16(&buffer[..length as usize])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Opened file path is invalid"))?;
    Ok(PathBuf::from(path))
}

/// Newer Windows file APIs report a 64-bit volume ID and a 128-bit file ID.
/// Older registrations can instead contain the BY_HANDLE_FILE_INFORMATION pair.
#[cfg(windows)]
pub fn windows_directory_file_id(path: &Path) -> io::Result<(u64, u128)> {
    use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
    };
    let file = open_readonly_file_nofollow(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a local directory",
        ));
    }
    let mut info = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.VolumeSerialNumber,
        u128::from_le_bytes(info.FileId.Identifier),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_path_of_the_open_handle() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("opened.txt");
        std::fs::write(&target, b"contents")?;
        let file = File::open(&target)?;
        let opened = opened_file_path(&file)?;
        assert_eq!(opened, target.canonicalize()?);
        Ok(())
    }

    #[test]
    fn opens_regular_file_without_following_the_file_or_parent_directory() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let directory = root.join("data");
        std::fs::create_dir(&directory)?;
        let target = directory.join("telemetry.json");
        std::fs::write(&target, br#"{"deviceMid":"fixture"}"#)?;
        let mut file = open_readonly_file_nofollow(&target)?;
        let mut contents = String::new();
        std::io::Read::read_to_string(&mut file, &mut contents)?;
        assert_eq!(contents, r#"{"deviceMid":"fixture"}"#);
        assert!(open_readonly_file_nofollow(Path::new("relative/telemetry.json")).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = root.join("outside");
            std::fs::create_dir(&outside)?;
            std::fs::write(outside.join("telemetry.json"), b"outside")?;
            let linked_parent = root.join("linked-parent");
            symlink(&outside, &linked_parent)?;
            assert!(open_readonly_file_nofollow(&linked_parent.join("telemetry.json")).is_err());

            let linked_file = directory.join("linked.json");
            symlink(&target, &linked_file)?;
            assert!(open_readonly_file_nofollow(&linked_file).is_err());
        }
        Ok(())
    }
}
