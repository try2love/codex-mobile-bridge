//! Pinned Unix provider records. All relative I/O stays beneath opened,
//! user-owned private directories; unrelated profile files are never changed.
use crate::{LocalDirectoryIdentity, secure_fs, verified_path::directory_identity};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CString, OsStr},
    fs::{File, Metadata},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};
const INVALID: &str = "Hosted Unix 私有资料、权限或目录身份已变化";
const LIMIT: u64 = 128 * 1024;

fn private(file: &File, directory: bool) -> Result<()> {
    let m = file.metadata()?;
    ensure!(
        m.uid() == secure_fs::effective_uid()
            && m.mode() & 0o7777 == if directory { 0o700 } else { 0o600 }
            && if directory {
                m.is_dir()
            } else {
                m.is_file() && m.nlink() == 1
            },
        INVALID
    );
    Ok(())
}
fn same(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}
fn name(name: &OsStr) -> Result<CString> {
    ensure!(
        !name.as_bytes().is_empty()
            && !name.as_bytes().contains(&b'/')
            && name != "."
            && name != "..",
        INVALID
    );
    Ok(CString::new(name.as_bytes())?)
}
fn create_at(parent: &File, filename: &OsStr, exclusive: bool) -> Result<File> {
    let name = name(filename)?;
    let flags = libc::O_RDWR
        | libc::O_CREAT
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | if exclusive { libc::O_EXCL } else { 0 };
    // SAFETY: parent is a pinned directory and name is one validated component.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    ensure!(fd >= 0, "{INVALID}: {}", std::io::Error::last_os_error());
    // SAFETY: openat returned this newly owned descriptor.
    let file = unsafe { File::from_raw_fd(fd) };
    private(&file, false)?;
    Ok(file)
}
fn directory_at(parent: &File, filename: &OsStr, create: bool) -> Result<File> {
    if create {
        let name = name(filename)?;
        // SAFETY: the pinned directory and single name stay live during mkdirat.
        if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            let error = std::io::Error::last_os_error();
            ensure!(
                error.kind() == std::io::ErrorKind::AlreadyExists,
                "{INVALID}: {error}"
            );
        }
    }
    let file = secure_fs::open_directory_at(parent, filename)?;
    private(&file, true)?;
    Ok(file)
}

pub fn pin_hosted_image(path: &Path) -> Result<File> {
    ensure!(path.is_absolute() && path.canonicalize()? == path, INVALID);
    let parent = secure_fs::open_absolute_directory_nofollow(path.parent().context(INVALID)?)?;
    let file =
        secure_fs::open_readonly_file_nofollow_at(&parent, path.file_name().context(INVALID)?)?;
    let m = file.metadata()?;
    ensure!(
        m.is_file()
            && m.nlink() == 1
            && m.mode() & 0o6022 == 0
            && m.mode() & 0o100 != 0
            && (m.uid() == 0 || m.uid() == secure_fs::effective_uid()),
        INVALID
    );
    ensure!(same(&m, &std::fs::metadata(path)?), INVALID);
    Ok(file)
}

#[derive(Clone, Copy)]
pub enum HostedRecord {
    Settings,
    Active,
    Launch,
}
impl HostedRecord {
    fn filename(self) -> &'static str {
        match self {
            Self::Settings => "settings.json",
            Self::Active => "active.json",
            Self::Launch => "launch.json",
        }
    }
}
pub struct HostedFiles {
    root: PathBuf,
    home: LocalDirectoryIdentity,
    identity: LocalDirectoryIdentity,
    pins: [File; 2],
}
impl HostedFiles {
    pub fn open(home: &Path, create: bool) -> Result<Option<Self>> {
        let parent = secure_fs::open_absolute_directory_nofollow(home)?;
        let m = parent.metadata()?;
        ensure!(
            m.uid() == secure_fs::effective_uid() && m.mode() & 0o022 == 0,
            INVALID
        );
        let root = home.join("bridge-rust-hosted");
        if !create && !secure_fs::entry_exists_nofollow(&parent, OsStr::new("bridge-rust-hosted"))?
        {
            return Ok(None);
        }
        let pin = directory_at(&parent, OsStr::new("bridge-rust-hosted"), create)?;
        let value = Self {
            home: directory_identity(home)?,
            identity: directory_identity(&root)?,
            root,
            pins: [parent, pin],
        };
        value.verify()?;
        Ok(Some(value))
    }
    pub fn home_identity(&self) -> &LocalDirectoryIdentity {
        &self.home
    }
    pub fn record_path(&self, record: HostedRecord) -> PathBuf {
        self.root.join(record.filename())
    }
    pub fn verify(&self) -> Result<()> {
        let parent =
            secure_fs::open_absolute_directory_nofollow(Path::new(&self.home.canonical_path))?;
        let root = secure_fs::open_directory_at(&parent, OsStr::new("bridge-rust-hosted"))?;
        private(&root, true)?;
        let m = parent.metadata()?;
        ensure!(
            m.uid() == secure_fs::effective_uid()
                && m.mode() & 0o022 == 0
                && same(&m, &self.pins[0].metadata()?)
                && same(&root.metadata()?, &self.pins[1].metadata()?)
                && directory_identity(Path::new(&self.home.canonical_path))? == self.home
                && directory_identity(&self.root)? == self.identity,
            INVALID
        );
        Ok(())
    }
    fn lock_named(&self, filename: &str) -> Result<File> {
        self.verify()?;
        let file = create_at(&self.pins[1], OsStr::new(filename), false)?;
        // SAFETY: file is an owned verified regular descriptor; the lock never blocks a UI thread.
        ensure!(
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
            "Hosted 资料正由另一操作使用"
        );
        self.verify()?;
        Ok(file)
    }
    pub fn lock(&self) -> Result<File> {
        self.lock_named("writer.lock")
    }
    pub fn lock_launch(&self) -> Result<File> {
        self.lock_named("launch.lock")
    }
    pub fn lock_initialization(&self) -> Result<File> {
        self.lock_named("desktop-initialization.lock")
    }
    pub fn read(&self, record: HostedRecord) -> Result<Option<Vec<u8>>> {
        self.verify()?;
        let filename = OsStr::new(record.filename());
        if !secure_fs::entry_exists_nofollow(&self.pins[1], filename)? {
            return Ok(None);
        }
        let mut file = secure_fs::open_readonly_file_nofollow_at(&self.pins[1], filename)?;
        private(&file, false)?;
        let mut bytes = Vec::new();
        (&mut file).take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, INVALID);
        let after = secure_fs::open_readonly_file_nofollow_at(&self.pins[1], filename)?;
        private(&after, false)?;
        ensure!(same(&file.metadata()?, &after.metadata()?), INVALID);
        self.verify()?;
        Ok(Some(bytes))
    }
    /// Caller holds the corresponding writer/launch lock. Expected bytes are checked twice.
    pub fn replace(
        &self,
        record: HostedRecord,
        expected: Option<&[u8]>,
        bytes: &[u8],
    ) -> Result<()> {
        ensure!(
            bytes.len() as u64 <= LIMIT && self.read(record)?.as_deref() == expected,
            INVALID
        );
        let temporary = CString::new(format!("pending-{}", uuid::Uuid::new_v4()))?;
        let mut file = create_at(&self.pins[1], OsStr::from_bytes(temporary.as_bytes()), true)?;
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            ensure!(self.read(record)?.as_deref() == expected, INVALID);
            let target = CString::new(record.filename())?;
            // SAFETY: both single-component names are relative to the same pinned directory.
            ensure!(
                unsafe {
                    libc::renameat(
                        self.pins[1].as_raw_fd(),
                        temporary.as_ptr(),
                        self.pins[1].as_raw_fd(),
                        target.as_ptr(),
                    )
                } == 0,
                INVALID
            );
            self.pins[1].sync_all()?;
            self.verify()
        })();
        // SAFETY: this unique pending name can only remove our own temporary entry.
        unsafe { libc::unlinkat(self.pins[1].as_raw_fd(), temporary.as_ptr(), 0) };
        result
    }
    pub fn remove_active(&self, expected: &[u8]) -> Result<()> {
        ensure!(
            self.read(HostedRecord::Active)?.as_deref() == Some(expected),
            INVALID
        );
        // SAFETY: the fixed record is relative to the pinned private root.
        ensure!(
            unsafe { libc::unlinkat(self.pins[1].as_raw_fd(), c"active.json".as_ptr(), 0) } == 0,
            INVALID
        );
        self.pins[1].sync_all()?;
        self.verify()
    }
    pub fn install_adapter(&self, source: &Path) -> Result<PathBuf> {
        self.verify()?;
        let mut file = pin_hosted_image(source)?;
        let mut bytes = Vec::new();
        (&mut file)
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 64 * 1024 * 1024
                && bytes.len() >= 4
                && matches!(
                    &bytes[..4],
                    b"\x7fELF"
                        | b"\xcf\xfa\xed\xfe"
                        | b"\xfe\xed\xfa\xcf"
                        | b"\xca\xfe\xba\xbe"
                        | b"\xbe\xba\xfe\xca"
                ),
            INVALID
        );
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let bin = directory_at(&self.pins[1], OsStr::new("bin"), true)?;
        let generation = directory_at(&bin, OsStr::new(&digest), true)?;
        let filename = OsStr::new("bridge-codex-hosted");
        if !secure_fs::entry_exists_nofollow(&generation, filename)? {
            let pending = CString::new(format!("pending-{}", uuid::Uuid::new_v4()))?;
            let result = (|| {
                let mut target =
                    create_at(&generation, OsStr::from_bytes(pending.as_bytes()), true)?;
                target.write_all(&bytes)?;
                // SAFETY: only the newly created regular adapter receives executable permission.
                ensure!(
                    unsafe { libc::fchmod(target.as_raw_fd(), 0o700) } == 0,
                    INVALID
                );
                target.sync_all()?;
                #[cfg(target_os = "linux")]
                // SAFETY: the pinned directory and both fixed single names remain live.
                let renamed = unsafe {
                    libc::renameat2(
                        generation.as_raw_fd(),
                        pending.as_ptr(),
                        generation.as_raw_fd(),
                        c"bridge-codex-hosted".as_ptr(),
                        libc::RENAME_NOREPLACE,
                    )
                };
                #[cfg(target_os = "macos")]
                // SAFETY: RENAME_EXCL prevents replacing a previously published executable.
                let renamed = unsafe {
                    libc::renameatx_np(
                        generation.as_raw_fd(),
                        pending.as_ptr(),
                        generation.as_raw_fd(),
                        c"bridge-codex-hosted".as_ptr(),
                        libc::RENAME_EXCL,
                    )
                };
                if renamed != 0 {
                    let error = std::io::Error::last_os_error();
                    ensure!(
                        error.kind() == std::io::ErrorKind::AlreadyExists,
                        "{INVALID}: {error}"
                    );
                }
                generation.sync_all()?;
                Ok::<_, anyhow::Error>(())
            })();
            // SAFETY: remove only this operation's unique unpublished temporary file.
            unsafe { libc::unlinkat(generation.as_raw_fd(), pending.as_ptr(), 0) };
            result?;
        }
        let path = self.root.join("bin").join(digest).join(filename);
        self.verify_adapter(&path)?;
        self.verify()?;
        Ok(path)
    }
    pub fn verify_adapter(&self, path: &Path) -> Result<File> {
        self.verify()?;
        let relative = path.strip_prefix(self.root.join("bin"))?;
        let parts = relative.components().collect::<Vec<_>>();
        ensure!(
            parts.len() == 2 && parts[1].as_os_str() == "bridge-codex-hosted",
            INVALID
        );
        let digest = parts[0].as_os_str().to_str().context(INVALID)?;
        ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            INVALID
        );
        let bin = directory_at(&self.pins[1], OsStr::new("bin"), false)?;
        let generation = directory_at(&bin, OsStr::new(digest), false)?;
        let mut file = pin_hosted_image(path)?;
        let m = file.metadata()?;
        ensure!(
            m.uid() == secure_fs::effective_uid()
                && m.mode() & 0o7777 == 0o700
                && m.len() <= 64 * 1024 * 1024,
            INVALID
        );
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash)?;
        ensure!(format!("{:x}", hash.finalize()) == digest, INVALID);
        let current = secure_fs::open_readonly_file_nofollow_at(
            &generation,
            OsStr::new("bridge-codex-hosted"),
        )?;
        ensure!(same(&m, &current.metadata()?), INVALID);
        self.verify()?;
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    #[test]
    fn adapter_publication_is_immutable_and_ignores_interrupted_staging() -> Result<()> {
        let home = tempfile::tempdir()?;
        let home = home.path().canonicalize()?;
        let files = HostedFiles::open(&home, true)?.context(INVALID)?;
        let _lock = files.lock()?;
        let source = home.join("source");
        let bytes = b"\x7fELFisolated-provider-image";
        fs::write(&source, bytes)?;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o700))?;
        let path = files.install_adapter(&source)?;
        let object = fs::metadata(&path)?.ino();
        let interrupted = path
            .parent()
            .context(INVALID)?
            .join(format!("pending-{}", uuid::Uuid::new_v4()));
        fs::write(interrupted, b"incomplete")?;
        assert_eq!(files.install_adapter(&source)?, path);
        assert_eq!(fs::metadata(&path)?.ino(), object);
        fs::write(&path, b"tampered")?;
        assert!(files.install_adapter(&source).is_err());
        assert_eq!(fs::read(&path)?, b"tampered");
        Ok(())
    }
    #[test]
    fn records_are_private_bounded_and_compare_expected_bytes() -> Result<()> {
        let home = tempfile::tempdir()?;
        let home = home.path().canonicalize()?;
        let files = HostedFiles::open(&home, true)?.context(INVALID)?;
        let _lock = files.lock()?;
        assert!(files.lock().is_err());
        files.replace(HostedRecord::Settings, None, b"original")?;
        assert!(
            files
                .replace(HostedRecord::Settings, None, b"stale")
                .is_err()
        );
        assert_eq!(
            files.read(HostedRecord::Settings)?.as_deref(),
            Some(b"original".as_slice())
        );
        fs::set_permissions(
            files.record_path(HostedRecord::Settings),
            fs::Permissions::from_mode(0o644),
        )?;
        assert!(files.read(HostedRecord::Settings).is_err());
        Ok(())
    }
    #[test]
    fn symlink_hardlink_and_replaced_private_directory_are_rejected() -> Result<()> {
        let home = tempfile::tempdir()?;
        let home = home.path().canonicalize()?;
        let files = HostedFiles::open(&home, true)?.context(INVALID)?;
        let external = home.join("unrelated");
        fs::write(&external, b"preserved")?;
        fs::set_permissions(&external, fs::Permissions::from_mode(0o600))?;
        let record = files.record_path(HostedRecord::Active);
        symlink(&external, &record)?;
        assert!(files.read(HostedRecord::Active).is_err());
        fs::remove_file(&record)?;
        fs::hard_link(&external, &record)?;
        assert!(files.read(HostedRecord::Active).is_err());
        fs::remove_file(record)?;
        fs::rename(&files.root, home.join("original-root"))?;
        fs::create_dir(&files.root)?;
        fs::set_permissions(&files.root, fs::Permissions::from_mode(0o700))?;
        assert!(files.verify().is_err());
        assert_eq!(fs::read(external)?, b"preserved");
        Ok(())
    }
}
