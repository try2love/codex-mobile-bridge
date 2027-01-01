//! The per-user NSIS registration is the only source of an installation path.
//! Check all components again when reading an interrupted directory exchange.
use crate::verified_path::{
    directory_identity, directory_metadata, file_identity, is_reparse, read_verified_file,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
use winreg::{
    RegKey,
    enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY,
    },
};

// electron-builder's per-user AppId UUID. The packaging check also compares
// it to the UUID derived from package.json, independently of the version.
pub const PRODUCT_GUID: &str = "36883bea-4af2-555e-ace9-54ede116018b";
pub const EXECUTABLE: &str = "Codex Mobile Bridge.exe";
pub const UNINSTALLER: &str = "Uninstall Codex Mobile Bridge.exe";
pub const FILES: [&str; 13] = [
    EXECUTABLE,
    "LICENSE",
    "NOTICE",
    "README.md",
    "resources/remote/bridge-remote-linux-x64/bridge-remote",
    "resources/remote/bridge-remote-linux-x64/bridge-remote.manifest.json",
    "resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.exe",
    "resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.manifest.json",
    "resources/vnt/bridge-vnt.exe",
    "resources/vnt/bridge-vnt.sha256",
    "resources/vnt/VNT-Apache-2.0.txt",
    "resources/vnt/Bridge-VNT-LICENSE.txt",
    "resources/vnt/bridge-vnt-source.tar.gz",
];
const MARKER: &str = "BridgeRustInstallV1";
const CHANGED: &str = "Windows 安装目录或登记已变化";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub version: String,
    pub payload: String,
    pub uninstaller: String,
}

fn file_digest(root: &Path, name: &str) -> Result<[u8; 32]> {
    let path = root.join(name);
    let metadata = fs::symlink_metadata(&path)?;
    ensure!(
        metadata.is_file() && !is_reparse(&metadata) && file_identity(&path, &metadata)?.links == 1,
        CHANGED
    );
    let bytes = read_verified_file(&path, None, 256 * 1024 * 1024, "安装文件")?.context(CHANGED)?;
    ensure!(!bytes.is_empty(), CHANGED);
    Ok(Sha256::digest(bytes).into())
}

impl Build {
    pub fn inspect(root: &Path, version: &str) -> Result<Self> {
        let identity = directory_identity(root)?;
        // Preserve the verified six-file and eight-file layouts for rollback.
        let hosted = directory_metadata(&root.join("resources/codex"))?.is_some();
        let vnt = directory_metadata(&root.join("resources/vnt"))?.is_some();
        ensure!(!vnt || hosted, CHANGED);
        for (directory, expected) in [
            ("", 6),
            ("resources", 1 + usize::from(hosted) + usize::from(vnt)),
            ("resources/remote", 1),
            ("resources/remote/bridge-remote-linux-x64", 2),
        ] {
            let path = root.join(directory);
            directory_identity(&path)?;
            let entries = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
            ensure!(entries.len() == expected, CHANGED);
        }
        if hosted {
            for (directory, expected) in [
                ("resources/codex", 1),
                ("resources/codex/bridge-codex-hosted-windows-x64", 2),
            ] {
                let path = root.join(directory);
                directory_identity(&path)?;
                let entries = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
                ensure!(entries.len() == expected, CHANGED);
            }
        }
        if vnt {
            let path = root.join("resources/vnt");
            directory_identity(&path)?;
            ensure!(
                fs::read_dir(path)?
                    .collect::<std::io::Result<Vec<_>>>()?
                    .len()
                    == 5,
                CHANGED
            );
        }
        let mut payload = Sha256::new();
        let files = if vnt {
            &FILES[..]
        } else if hosted {
            &FILES[..8]
        } else {
            &FILES[..6]
        };
        for name in files {
            payload.update(file_digest(root, name)?);
        }
        let uninstaller = file_digest(root, UNINSTALLER)?;
        ensure!(directory_identity(root)? == identity, CHANGED);
        Ok(Self {
            version: version.to_owned(),
            payload: format!("{:x}", payload.finalize()),
            uninstaller: format!("{:x}", sha2::digest::Output::<Sha256>::from(uninstaller)),
        })
    }

    pub fn check(&self, path: &Path) -> Result<()> {
        ensure!(Self::inspect(path, &self.version)? == *self, CHANGED);
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedBuild {
    pub slot: Uuid,
    pub build: Build,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Exchange {
    pub incoming: SavedBuild,
    pub outgoing: Uuid,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub directory: PathBuf,
    pub current: Build,
    pub backups: Vec<SavedBuild>,
    pub pending: Option<Exchange>,
}

pub struct Registration {
    guid: Uuid,
    pub directory: PathBuf,
    pub version: String,
    display_name: String,
    pub receipt: Option<Receipt>,
}

fn display_name(version: &str) -> String {
    format!("Codex Mobile Bridge {version}")
}

impl Registration {
    pub fn running_desktop(version: &str) -> Result<Self> {
        let current = Self::open(Uuid::parse_str(PRODUCT_GUID)?)?;
        let executable = current.directory.join(EXECUTABLE);
        ensure!(
            current.version == version
                && executable.canonicalize()? == std::env::current_exe()?.canonicalize()?,
            CHANGED
        );
        current.check_current()?;
        Ok(current)
    }

    // Pin both the verified file and its directory until CreateProcess
    // opens the image. Do not pass shell text or any renderer arguments.
    pub fn start_upgrade(&self, path: &Path, expected_size: u64, digest: &str) -> Result<()> {
        let parent = path.parent().context(CHANGED)?;
        let identity = directory_identity(parent)?;
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let metadata = file.metadata()?;
        let opened = crate::verified_path::file_identity_from_handle(&file, &metadata)?;
        ensure!(
            metadata.is_file()
                && !is_reparse(&metadata)
                && metadata.len() == expected_size
                && opened.links == 1,
            CHANGED
        );
        let mut hash = Sha256::new();
        let count = std::io::copy(&mut (&file).take(expected_size + 1), &mut hash)?;
        ensure!(
            count == expected_size && format!("{:x}", hash.finalize()) == digest,
            CHANGED
        );
        self.check_current()?;
        self.recheck()?;
        ensure!(
            directory_identity(parent)? == identity
                && file_identity(path, &fs::symlink_metadata(path)?)? == opened,
            CHANGED
        );
        std::process::Command::new(path)
            .arg("--bridge-upgrade")
            .current_dir(parent)
            .spawn()
            .context("无法打开已校验的安装器")?;
        Ok(())
    }

    fn keys(guid: Uuid) -> (String, String) {
        (
            format!(r"Software\{guid}"),
            format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{guid}"),
        )
    }

    pub fn open(guid: Uuid) -> Result<Self> {
        let (install, uninstall) = Self::keys(guid);
        let query = KEY_QUERY_VALUE | KEY_WOW64_64KEY;
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        for key in [&install, &uninstall] {
            ensure!(
                matches!(machine.open_subkey_with_flags(key, query), Err(e) if e.kind() == ErrorKind::NotFound),
                "检测到全机安装或无法核对登记"
            );
        }
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let location: String = user
            .open_subkey_with_flags(install, query)?
            .get_value("InstallLocation")?;
        let directory = PathBuf::from(&location);
        ensure!(
            directory.is_absolute() && directory.file_name().is_some() && !location.contains('"'),
            CHANGED
        );
        directory_identity(directory.parent().context(CHANGED)?)?;
        let key = user.open_subkey_with_flags(uninstall, query)?;
        let command: String = key.get_value("UninstallString")?;
        ensure!(
            command
                == format!(
                    r#""{}" /currentuser"#,
                    directory.join(UNINSTALLER).display()
                ),
            CHANGED
        );
        let version: String = key.get_value("DisplayVersion")?;
        let name: String = key.get_value("DisplayName")?;
        let receipt = match key.get_value::<String, _>(MARKER) {
            Ok(value) => {
                ensure!(value.len() <= 1024 * 1024, CHANGED);
                let record: Receipt = serde_json::from_str(&value)?;
                ensure!(record.directory == directory, CHANGED);
                Some(record)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        // A crash between the two display writes leaves the incoming name
        // with the outgoing version. Earlier swaps only wrote DisplayVersion.
        let known_name = receipt.as_ref().is_some_and(|record| {
            name == display_name(&record.current.version)
                || record
                    .backups
                    .iter()
                    .chain(record.pending.iter().map(|p| &p.incoming))
                    .any(|saved| name == display_name(&saved.build.version))
        });
        ensure!(name == display_name(&version) || known_name, CHANGED);
        Ok(Self {
            guid,
            directory,
            version,
            display_name: name,
            receipt,
        })
    }

    pub fn check_current(&self) -> Result<&Receipt> {
        let receipt = self.receipt.as_ref().context("需要完整的 Rust 安装记录")?;
        ensure!(
            receipt.pending.is_none() && receipt.current.version == self.version,
            CHANGED
        );
        receipt.current.check(&self.directory)?;
        Ok(receipt)
    }
    /// Completes registration only after the caller matches a reviewed package baseline.
    pub fn adopt_verified(&mut self, build: &Build) -> Result<Receipt> {
        ensure!(
            self.receipt
                .as_ref()
                .is_none_or(|receipt| receipt.current == *build
                    && receipt.backups.is_empty()
                    && receipt.pending.is_none()),
            CHANGED
        );
        self.recheck()?;
        build.check(&self.directory)?;
        let receipt = Receipt {
            directory: self.directory.clone(),
            current: build.clone(),
            backups: Vec::new(),
            pending: None,
        };
        // Publish the proof first so either display-field write can be recovered.
        self.publish(receipt.clone())?;
        self.set_display_version(&build.version)?;
        self.check_current()?;
        Ok(receipt)
    }

    pub fn recheck(&self) -> Result<()> {
        let current = Self::open(self.guid)?;
        ensure!(
            self.directory == current.directory
                && self.version == current.version
                && self.display_name == current.display_name
                && self.receipt == current.receipt,
            CHANGED
        );
        Ok(())
    }

    fn writer(&self) -> Result<RegKey> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(Self::keys(self.guid).1, KEY_SET_VALUE | KEY_WOW64_64KEY)?;
        self.recheck()?;
        Ok(key)
    }

    pub fn publish(&mut self, receipt: Receipt) -> Result<()> {
        ensure!(receipt.directory == self.directory, CHANGED);
        let data = serde_json::to_string(&receipt)?;
        ensure!(data.len() <= 1024 * 1024, CHANGED);
        self.writer()?.set_value(MARKER, &data)?;
        self.receipt = Some(receipt);
        self.recheck()
    }

    pub fn set_display_version(&mut self, version: &str) -> Result<()> {
        let key = self.writer()?;
        let name = display_name(version);
        key.set_value("DisplayName", &name)?;
        self.display_name = name;
        self.recheck()?;
        key.set_value("DisplayVersion", &version)?;
        self.version = version.to_owned();
        self.recheck()
    }

    pub fn finish_legacy_rollback(&mut self, restored: &Build) -> Result<()> {
        let pending = self
            .receipt
            .as_ref()
            .and_then(|record| record.pending.as_ref());
        ensure!(
            self.version == restored.version
                && pending.is_some_and(|exchange| exchange.incoming.build == *restored),
            CHANGED
        );
        self.writer()?.delete_value(MARKER)?;
        self.receipt = None;
        self.recheck()
    }
}

#[cfg(test)]
mod payload_tests {
    use super::*;

    fn populate(root: &Path, files: &[&str]) -> Result<()> {
        for name in files.iter().copied().chain([UNINSTALLER]) {
            let path = root.join(name);
            fs::create_dir_all(path.parent().context(CHANGED)?)?;
            fs::write(path, name.as_bytes())?;
        }
        Ok(())
    }

    #[test]
    fn earlier_and_current_rust_installs_keep_exact_distinct_payloads() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let earlier = temp.path().join("earlier");
        let current = temp.path().join("current");
        populate(&earlier, &FILES[..6])?;
        populate(&current, &FILES)?;
        let old = Build::inspect(&earlier, "2.2.4")?;
        let new = Build::inspect(&current, "2.2.4")?;
        old.check(&earlier)?;
        new.check(&current)?;
        assert_ne!(old.payload, new.payload);
        assert!(old.check(&current).is_err());
        fs::write(current.join(FILES[6]), b"changed")?;
        assert!(new.check(&current).is_err());
        Ok(())
    }

    #[test]
    fn partial_hosted_payloads_and_user_additions_are_not_displaced() -> Result<()> {
        let temp = tempfile::tempdir()?;
        populate(temp.path(), &FILES)?;
        fs::remove_file(temp.path().join(FILES[7]))?;
        assert!(Build::inspect(temp.path(), "2.2.4").is_err());
        fs::write(temp.path().join(FILES[7]), b"restored")?;
        fs::create_dir(temp.path().join("resources/user-data"))?;
        assert!(Build::inspect(temp.path(), "2.2.4").is_err());
        Ok(())
    }

    #[test]
    fn verified_registration_repair_is_exact_idempotent_and_recovers_partial_display_writes()
    -> Result<()> {
        struct Cleanup {
            keys: (String, String),
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let user = RegKey::predef(HKEY_CURRENT_USER);
                let _ = user.delete_subkey_all(&self.keys.0);
                let _ = user.delete_subkey_all(&self.keys.1);
            }
        }
        for files in [&FILES[..6], &FILES[..8], &FILES[..]] {
            let temp = tempfile::tempdir()?;
            let install = temp.path().join("isolated install");
            populate(&install, files)?;
            let reviewed = Build::inspect(&install, "2.2.5")?;
            let guid = Uuid::new_v4();
            let keys = Registration::keys(guid);
            let _cleanup = Cleanup { keys: keys.clone() };
            let user = RegKey::predef(HKEY_CURRENT_USER);
            let (product, _) = user.create_subkey(&keys.0)?;
            product.set_value("InstallLocation", &install.to_str().context(CHANGED)?)?;
            let (uninstall, _) = user.create_subkey(&keys.1)?;
            uninstall.set_value(
                "UninstallString",
                &format!(r#""{}" /currentuser"#, install.join(UNINSTALLER).display()),
            )?;
            uninstall.set_value("DisplayName", &display_name("2.2.3"))?;
            uninstall.set_value("DisplayVersion", &"2.2.3")?;
            let mut registration = Registration::open(guid)?;
            assert!(registration.check_current().is_err());
            let mut altered = reviewed.clone();
            altered.uninstaller = "0".repeat(64);
            assert!(registration.adopt_verified(&altered).is_err());
            assert!(Registration::open(guid)?.receipt.is_none());
            // The installer can resume after publishing its proof but before updating display metadata.
            registration.publish(Receipt {
                directory: install.clone(),
                current: reviewed.clone(),
                backups: vec![],
                pending: None,
            })?;
            let receipt = registration.adopt_verified(&reviewed)?;
            assert_eq!(receipt.current, reviewed);
            assert_eq!(registration.version, "2.2.5");
            assert_eq!(registration.display_name, display_name("2.2.5"));
            registration.adopt_verified(&reviewed)?;
            Registration::open(guid)?.check_current()?;
            fs::write(install.join("unexpected.txt"), b"user-owned")?;
            assert!(registration.adopt_verified(&reviewed).is_err());
            assert_eq!(fs::read(install.join("unexpected.txt"))?, b"user-owned");
        }
        Ok(())
    }
}
