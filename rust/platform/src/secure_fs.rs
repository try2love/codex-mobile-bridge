use std::{
    ffi::{CStr, CString, OsStr, OsString},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path},
    sync::OnceLock,
};

pub fn open_absolute_directory_nofollow(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory path must be absolute",
        ));
    }
    let mut current = open_root_directory()?;
    for component in path.components() {
        match component {
            Component::RootDir | Component::Prefix(_) => {}
            Component::Normal(name) => current = open_directory_at(&current, name)?,
            Component::CurDir | Component::ParentDir => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "directory path is not normalized",
                ));
            }
        }
    }
    Ok(current)
}

pub fn open_directory_at(parent: &File, name: &OsStr) -> io::Result<File> {
    open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY)
}

pub fn open_readonly_file_at(parent: &File, name: &OsStr) -> io::Result<File> {
    open_at(parent, name, libc::O_RDONLY)
}

pub fn open_readonly_file_nofollow_at(parent: &File, name: &OsStr) -> io::Result<File> {
    open_at(parent, name, libc::O_RDONLY | libc::O_NONBLOCK)
}

pub fn entry_exists_nofollow(parent: &File, name: &OsStr) -> io::Result<bool> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path component"))?;
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    let result = unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::NotFound {
        Ok(false)
    } else {
        Err(error)
    }
}

pub fn directory_names(directory: &File) -> io::Result<Vec<OsString>> {
    let dot = CString::new(".").expect("dot path has no nul byte");
    let descriptor = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            dot.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    let stream = unsafe { libc::fdopendir(descriptor) };
    if stream.is_null() {
        unsafe { libc::close(descriptor) };
        return Err(io::Error::last_os_error());
    }
    let mut names = Vec::new();
    let mut read_error = None;
    loop {
        clear_errno();
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error().unwrap_or_default() != 0 {
                read_error = Some(error);
            }
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        names.push(OsString::from_vec(name.to_bytes().to_vec()));
    }
    let result = unsafe { libc::closedir(stream) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    if let Some(error) = read_error {
        return Err(error);
    }
    Ok(names)
}

pub struct DirectoryEntry {
    pub name: OsString,
    pub directory: bool,
    pub file: bool,
    pub size: Option<u64>,
    pub modified: Option<std::time::SystemTime>,
}

/// Enumerate and stat children relative to one retained directory descriptor.
pub fn directory_entries_nofollow(directory: &File) -> io::Result<Vec<DirectoryEntry>> {
    let mut entries = Vec::new();
    for name in directory_names(directory)? {
        let component = CString::new(name.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "NUL in directory entry"))?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: directory and component are live; fstatat initializes stat on success.
        if unsafe {
            libc::fstatat(
                directory.as_raw_fd(),
                component.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            if io::Error::last_os_error().kind() == io::ErrorKind::NotFound {
                continue;
            }
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful fstatat initialized the complete metadata.
        let stat = unsafe { stat.assume_init() };
        let kind = stat.st_mode & libc::S_IFMT;
        let modified = u64::try_from(stat.st_mtime).ok().and_then(|seconds| {
            let nanos = u32::try_from(stat.st_mtime_nsec).ok()?;
            if nanos >= 1_000_000_000 {
                return None;
            }
            std::time::UNIX_EPOCH.checked_add(std::time::Duration::new(seconds, nanos))
        });
        entries.push(DirectoryEntry {
            name,
            directory: kind == libc::S_IFDIR,
            file: kind == libc::S_IFREG,
            size: (kind == libc::S_IFREG)
                .then(|| u64::try_from(stat.st_size).ok())
                .flatten(),
            modified,
        });
    }
    Ok(entries)
}

pub fn effective_uid() -> u32 {
    unsafe { libc::geteuid() }
}

pub fn local_archive_domain() -> io::Result<String> {
    static DOMAIN: OnceLock<String> = OnceLock::new();
    if let Some(domain) = DOMAIN.get() {
        return Ok(domain.clone());
    }
    let domain = load_local_archive_domain()?;
    let _ = DOMAIN.set(domain.clone());
    Ok(DOMAIN.get().cloned().unwrap_or(domain))
}

#[cfg(target_os = "linux")]
fn load_local_archive_domain() -> io::Result<String> {
    let machine_id = std::fs::read_to_string("/etc/machine-id")?;
    format_linux_archive_domain(&machine_id)
}

#[cfg(target_os = "macos")]
fn load_local_archive_domain() -> io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::process::Command;

    let output = Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Claude archive host identity is unavailable",
        ));
    }
    let output = String::from_utf8(output.stdout)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let uuid = output
        .lines()
        .find(|line| line.contains("IOPlatformUUID"))
        .and_then(|line| {
            line.split_once('=')
                .map(|(_, value)| value.trim().trim_matches('"'))
        })
        .filter(|value| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Claude archive host identity is unavailable",
            )
        })?;
    let digest = Sha256::digest(uuid.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        write!(&mut hex, "{byte:02x}").expect("writing to a string cannot fail");
    }
    Ok(format!("darwin:{hex}"))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn load_local_archive_domain() -> io::Result<String> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Claude archive host identity is unsupported on this platform",
    ))
}

fn open_root_directory() -> io::Result<File> {
    let path = CString::new("/").expect("root path has no nul byte");
    let descriptor = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    file_from_descriptor(descriptor)
}

fn open_at(parent: &File, name: &OsStr, flags: libc::c_int) -> io::Result<File> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path component"))?;
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0,
        )
    };
    file_from_descriptor(descriptor)
}

fn file_from_descriptor(descriptor: libc::c_int) -> io::Result<File> {
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

fn clear_errno() {
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = 0;
    }
    #[cfg(target_os = "macos")]
    unsafe {
        *libc::__error() = 0;
    }
}

#[cfg(target_os = "linux")]
fn format_linux_archive_domain(machine_id: &str) -> io::Result<String> {
    let machine_id = machine_id.trim();
    if machine_id.len() != 32 || !machine_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Claude archive host identity is unavailable",
        ));
    }
    Ok(format!("linux:{machine_id}"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn descriptor_relative_access_rejects_symlinks_and_lists_names() {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("file.txt"), "safe").unwrap();
        let outside = root.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(&outside, source.join("linked-dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), source.join("linked-file")).unwrap();

        let directory = open_absolute_directory_nofollow(&source).unwrap();
        let names = directory_names(&directory).unwrap();
        let repeated_names = directory_names(&directory).unwrap();
        assert!(names.iter().any(|name| name == OsStr::new("file.txt")));
        assert!(
            repeated_names
                .iter()
                .any(|name| name == OsStr::new("file.txt"))
        );
        assert!(entry_exists_nofollow(&directory, OsStr::new("linked-file")).unwrap());
        assert!(!entry_exists_nofollow(&directory, OsStr::new("missing")).unwrap());
        assert!(open_directory_at(&directory, OsStr::new("linked-dir")).is_err());
        assert!(open_readonly_file_at(&directory, OsStr::new("linked-file")).is_err());
        assert_eq!(
            std::io::read_to_string(
                open_readonly_file_at(&directory, OsStr::new("file.txt")).unwrap()
            )
            .unwrap(),
            "safe"
        );
    }

    #[test]
    fn retained_listing_cannot_follow_a_replaced_parent_or_child() {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        let outside = root.path().join("outside");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(source.join("safe.txt"), "safe").unwrap();
        fs::write(outside.join("secret.txt"), "private").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), source.join("linked")).unwrap();
        let directory = open_absolute_directory_nofollow(&source).unwrap();
        fs::rename(&source, root.path().join("retained")).unwrap();
        std::os::unix::fs::symlink(&outside, &source).unwrap();
        let entries = directory_entries_nofollow(&directory).unwrap();
        assert!(
            entries
                .iter()
                .any(|entry| entry.name == OsStr::new("safe.txt")
                    && entry.file
                    && entry.size == Some(4))
        );
        assert!(
            !entries
                .iter()
                .any(|entry| entry.name == OsStr::new("secret.txt"))
        );
        let linked = entries
            .iter()
            .find(|entry| entry.name == OsStr::new("linked"))
            .unwrap();
        assert!(!linked.directory && !linked.file && linked.size.is_none());
        assert!(open_absolute_directory_nofollow(&source).is_err());
    }

    #[test]
    fn canonical_linux_domain_parser_requires_a_full_machine_identifier() {
        assert_eq!(
            format_linux_archive_domain("0123456789abcdef0123456789abcdef\n").unwrap(),
            "linux:0123456789abcdef0123456789abcdef"
        );
        assert!(format_linux_archive_domain("not-an-id").is_err());
    }
}
