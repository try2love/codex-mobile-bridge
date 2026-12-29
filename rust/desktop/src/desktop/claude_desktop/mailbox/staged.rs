//! No connector chat exists yet. The renderer writes one authenticated reply
//! at a time into its own profile and waits for a signed acknowledgement.
use super::{INVALID, MAX_PACKET};
use anyhow::{Context, Result, ensure};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use bridge_platform::{
    LocalDirectoryIdentity, opened_file_path,
    verified_path::{directory_identity, file_identity_from_handle, is_reparse},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
};

pub(super) struct Receiver {
    profile: LocalDirectoryIdentity,
    root: PathBuf,
    folder: Option<(PathBuf, LocalDirectoryIdentity)>,
    suffix: String,
    key: LessSafeKey,
    discover: Instant,
}

fn uuid_directories(root: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(root)?.take(4096) {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.len() == 36
            && Uuid::parse_str(name).is_ok()
            && entry.file_type()?.is_dir()
            && directory_identity(&entry.path()).is_ok()
        {
            ensure!(dirs.len() < 64, INVALID);
            dirs.push(entry.path());
        }
    }
    Ok(dirs)
}

impl Receiver {
    pub(super) fn active(&self) -> bool {
        self.folder.is_some()
    }

    pub fn new(profile: &Path, token: &str) -> Result<Self> {
        let digest = |prefix: &str| {
            Sha256::new()
                .chain_update(prefix)
                .chain_update(token)
                .finalize()
        };
        let tag = hex::encode(digest("cmb-reply-name:"));
        let key = UnboundKey::new(&AES_256_GCM, &digest("cmb-reply-key:"))
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        Ok(Self {
            profile: directory_identity(profile)?,
            root: profile.join("pending-uploads"),
            folder: None,
            suffix: format!("-cmb-{}.bin", &tag[..32]),
            key: LessSafeKey::new(key),
            discover: Instant::now(),
        })
    }

    pub fn next(&mut self) -> Result<Option<(File, Vec<u8>)>> {
        if let Some((folder, expected)) = &self.folder {
            ensure!(directory_identity(folder)? == *expected, INVALID);
            return self.find(folder, expected);
        }
        if Instant::now() < self.discover {
            return Ok(None);
        }
        self.discover = Instant::now() + Duration::from_millis(500);
        ensure!(
            directory_identity(self.root.parent().context(INVALID)?)? == self.profile,
            INVALID
        );
        if !self.root.try_exists()? {
            return Ok(None);
        }
        directory_identity(&self.root)?;
        let mut folders = vec![self.root.clone()];
        for account in uuid_directories(&self.root)? {
            folders.extend(uuid_directories(&account)?);
            ensure!(folders.len() <= 128, INVALID);
        }
        for folder in folders {
            let expected = directory_identity(&folder)?;
            if let Some(packet) = self.find(&folder, &expected)? {
                self.folder = Some((folder, expected));
                return Ok(Some(packet));
            }
        }
        Ok(None)
    }

    fn find(
        &self,
        folder: &Path,
        expected: &LocalDirectoryIdentity,
    ) -> Result<Option<(File, Vec<u8>)>> {
        for entry in fs::read_dir(folder)?.take(8192) {
            let entry = entry?;
            let name = entry.file_name();
            let Some(prefix) = name.to_str().and_then(|s| s.strip_suffix(&self.suffix)) else {
                continue;
            };
            if prefix.len() != 36 || Uuid::parse_str(prefix).is_err() {
                continue;
            }
            // Deny concurrent writers and keep this exact handle through acknowledgement.
            let Ok(file) = File::options()
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(entry.path())
            else {
                continue;
            };
            let meta = file.metadata()?;
            ensure!(
                meta.is_file()
                    && !is_reparse(&meta)
                    && meta.len() <= MAX_PACKET + 28
                    && file_identity_from_handle(&file, &meta)?.links == 1,
                INVALID
            );
            let path = opened_file_path(&file)?;
            ensure!(
                path.file_name() == Some(name.as_os_str())
                    && directory_identity(path.parent().context(INVALID)?)? == *expected,
                INVALID
            );
            if meta.len() <= 28 {
                continue;
            }
            let mut bytes = Vec::with_capacity(meta.len() as usize);
            (&file).take(MAX_PACKET + 29).read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 == meta.len(), INVALID);
            let (nonce, body) = bytes.split_at_mut(12);
            let nonce =
                Nonce::try_assume_unique_for_key(nonce).map_err(|_| anyhow::anyhow!(INVALID))?;
            let Ok(plain) = self.key.open_in_place(nonce, Aad::empty(), body) else {
                continue;
            };
            let size = plain.len();
            bytes.copy_within(12..12 + size, 0);
            bytes.truncate(size);
            return Ok(Some((file, bytes)));
        }
        Ok(None)
    }
}

pub(super) fn remove(file: File) -> Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    let result = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle().cast(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    ensure!(result != 0, "无法清理 Claude 暂存回执");
    Ok(())
}
