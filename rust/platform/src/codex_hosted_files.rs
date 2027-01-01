//! Only fixed, private provider records beneath a pinned selected Codex home.
use crate::{
    LocalDirectoryIdentity,
    codex_private::{PrivateUser, lock, pin},
    verified_path::{directory_identity, file_identity_from_handle, is_reparse},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, MoveFileExW,
};

const LIMIT: u64 = 128 * 1024;
const INVALID: &str = "无法核验 Hosted Desktop 私有资料";
pub fn pin_hosted_image(path: &Path) -> Result<File> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        INVALID
    );
    let canonical = path.canonicalize()?;
    crate::client_install::hosted_image_directory(&canonical)?;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&canonical)?;
    ensure!(
        file.metadata()?.is_file()
            && !is_reparse(&file.metadata()?)
            && crate::opened_file_path(&file)? == canonical,
        INVALID
    );
    Ok(file)
}
pub struct HostedFiles {
    root: PathBuf,
    home: LocalDirectoryIdentity,
    root_identity: LocalDirectoryIdentity,
    _pins: [File; 2],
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
impl HostedFiles {
    pub fn open(home: &Path, create: bool) -> Result<Option<Self>> {
        let home_pin = pin(home)?;
        let identity = directory_identity(home)?;
        let root = home.join("bridge-rust-hosted");
        let user = PrivateUser::current()?;
        if create {
            user.create_private(&root, true)?;
        } else if !root.try_exists()? {
            return Ok(None);
        }
        let root_pin = pin(&root)?;
        user.verify_private(&root_pin)?;
        let root_identity = directory_identity(&root)?;
        Ok(Some(Self {
            root,
            home: identity,
            root_identity,
            _pins: [home_pin, root_pin],
        }))
    }
    pub fn home_identity(&self) -> &LocalDirectoryIdentity {
        &self.home
    }
    pub fn record_path(&self, record: HostedRecord) -> PathBuf {
        self.root.join(record.filename())
    }
    pub fn verify(&self) -> Result<()> {
        ensure!(
            directory_identity(self.root.parent().context(INVALID)?)? == self.home
                && directory_identity(&self.root)? == self.root_identity,
            INVALID
        );
        PrivateUser::current()?.verify_private(&self._pins[1])
    }
    pub fn lock(&self) -> Result<File> {
        self.verify()?;
        lock(&self.root.join("writer.lock"), true)
    }
    pub fn lock_launch(&self) -> Result<File> {
        self.verify()?;
        lock(&self.root.join("launch.lock"), true)
    }

    /// The caller holds the writer lock and has checked the old generation.
    pub fn install_adapter(&self, source: &Path) -> Result<PathBuf> {
        const MAX_IMAGE: u64 = 64 * 1024 * 1024;
        self.verify()?;
        let mut source = pin_hosted_image(source)?;
        let mut bytes = Vec::new();
        (&mut source).take(MAX_IMAGE + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.starts_with(b"MZ") && bytes.len() as u64 <= MAX_IMAGE,
            INVALID
        );
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let user = PrivateUser::current()?;
        let bin = self.root.join("bin");
        let bin_pin = user.create_private(&bin, true)?;
        let generation = bin.join(&digest);
        let generation_pin = user.create_private(&generation, true)?;
        let path = generation.join("bridge-codex-hosted.exe");
        if !path.try_exists()? {
            let temporary = generation.join(format!("pending-{}.exe", uuid::Uuid::new_v4()));
            let result = (|| {
                let mut file = user.create_private(&temporary, false)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                let from = temporary
                    .as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect::<Vec<_>>();
                let to = path
                    .as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect::<Vec<_>>();
                // No replacement flag: a racing destination is never overwritten.
                if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                Ok::<_, anyhow::Error>(())
            })();
            if temporary.try_exists()? {
                fs::remove_file(&temporary)?;
            }
            result?;
        }
        user.verify_private(&bin_pin)?;
        user.verify_private(&generation_pin)?;
        self.verify_adapter(&path)?;
        self.verify()?;
        Ok(path.canonicalize()?)
    }

    pub fn verify_adapter(&self, path: &Path) -> Result<File> {
        self.verify()?;
        let generation = path.parent().context(INVALID)?;
        let bin = generation.parent().context(INVALID)?;
        ensure!(
            path.file_name()
                .is_some_and(|name| name == "bridge-codex-hosted.exe")
                && bin.canonicalize()? == self.root.join("bin").canonicalize()?,
            INVALID
        );
        let digest = generation
            .file_name()
            .and_then(|name| name.to_str())
            .context(INVALID)?;
        ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            INVALID
        );
        let user = PrivateUser::current()?;
        let _pins = [pin(bin)?, pin(generation)?];
        for file in &_pins {
            user.verify_private(file)?;
        }
        let mut file = pin_hosted_image(path)?;
        user.verify_private(&file)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.len() <= 64 * 1024 * 1024
                && file_identity_from_handle(&file, &metadata)?.links == 1,
            INVALID
        );
        let mut hasher = Sha256::new();
        std::io::copy(&mut file, &mut hasher)?;
        ensure!(format!("{:x}", hasher.finalize()) == digest, INVALID);
        self.verify()?;
        Ok(file)
    }
    pub fn read(&self, record: HostedRecord) -> Result<Option<Vec<u8>>> {
        self.verify()?;
        let path = self.record_path(record);
        let file = match File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && !is_reparse(&metadata)
                && metadata.len() <= LIMIT
                && file_identity_from_handle(&file, &metadata)?.links == 1,
            INVALID
        );
        PrivateUser::current()?.verify_private(&file)?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, INVALID);
        self.verify()?;
        Ok(Some(bytes))
    }
    /// Callers hold the corresponding provider writer or launch lock, and prove an
    /// old active generation is stopped before passing its exact prior bytes.
    pub fn replace(
        &self,
        record: HostedRecord,
        previous: Option<&[u8]>,
        bytes: &[u8],
    ) -> Result<()> {
        self.verify()?;
        ensure!(
            bytes.len() as u64 <= LIMIT && self.read(record)?.as_deref() == previous,
            INVALID
        );
        let temporary = self
            .root
            .join(format!("pending-{}.json", uuid::Uuid::new_v4()));
        let retired = self
            .root
            .join(format!("retired-{}.json", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = PrivateUser::current()?.create_private(&temporary, false)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            ensure!(self.read(record)?.as_deref() == previous, INVALID);
            let path = self.record_path(record);
            if previous.is_some() {
                fs::rename(&path, &retired)?;
            }
            if let Err(error) = fs::rename(&temporary, &path) {
                if previous.is_some() {
                    fs::rename(&retired, &path).context(INVALID)?;
                }
                return Err(error.into());
            }
            if previous.is_some() {
                fs::remove_file(&retired)?;
            }
            self.verify()?;
            Ok(())
        })();
        if temporary.exists() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
    pub fn remove_active(&self, expected: &[u8]) -> Result<()> {
        self.verify()?;
        ensure!(
            self.read(HostedRecord::Active)?.as_deref() == Some(expected),
            INVALID
        );
        fs::remove_file(self.record_path(HostedRecord::Active))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_records_require_exact_replacement_and_reject_unprotected_files() {
        let home = tempfile::tempdir().unwrap();
        let files = HostedFiles::open(home.path(), true).unwrap().unwrap();
        let _lock = files.lock().unwrap();
        files.replace(HostedRecord::Active, None, b"first").unwrap();
        assert_eq!(files.read(HostedRecord::Active).unwrap().unwrap(), b"first");
        assert!(
            files
                .replace(HostedRecord::Active, Some(b"wrong"), b"second")
                .is_err()
        );
        assert_eq!(files.read(HostedRecord::Active).unwrap().unwrap(), b"first");
        files
            .replace(HostedRecord::Active, Some(b"first"), b"second")
            .unwrap();
        assert!(files.remove_active(b"first").is_err());
        files.remove_active(b"second").unwrap();
        fs::write(files.record_path(HostedRecord::Active), b"unprotected").unwrap();
        assert!(files.read(HostedRecord::Active).is_err());
    }
    #[test]
    fn private_records_reject_hardlinks_and_concurrent_writers() {
        let home = tempfile::tempdir().unwrap();
        let files = HostedFiles::open(home.path(), true).unwrap().unwrap();
        let first = files.lock().unwrap();
        assert!(files.lock().is_err());
        files
            .replace(HostedRecord::Settings, None, b"settings")
            .unwrap();
        fs::hard_link(
            files.record_path(HostedRecord::Settings),
            home.path().join("other-link"),
        )
        .unwrap();
        assert!(files.read(HostedRecord::Settings).is_err());
        drop(first);
        assert!(files.lock().is_ok());
    }
    #[test]
    fn passive_discovery_does_not_create_state_and_oversized_writes_preserve_records() {
        let home = tempfile::tempdir().unwrap();
        assert!(HostedFiles::open(home.path(), false).unwrap().is_none());
        assert!(!home.path().join("bridge-rust-hosted").exists());
        let files = HostedFiles::open(home.path(), true).unwrap().unwrap();
        let _lock = files.lock().unwrap();
        files.replace(HostedRecord::Active, None, b"live").unwrap();
        assert!(
            files
                .replace(
                    HostedRecord::Active,
                    Some(b"live"),
                    &vec![0; LIMIT as usize + 1]
                )
                .is_err()
        );
        assert_eq!(files.read(HostedRecord::Active).unwrap().unwrap(), b"live");
        assert!(
            fs::rename(
                home.path().join("bridge-rust-hosted"),
                home.path().join("moved")
            )
            .is_err()
        );
    }
}
