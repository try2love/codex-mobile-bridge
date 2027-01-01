//! Share the maintenance locks and the per-home generation receipt with the
//! existing Windows adapter. A second shutdown signal can force an exit.
use super::CodexSocketOwner;
#[cfg(test)]
use crate::codex_private::BUSY;
use crate::{
    codex_private::{PrivateUser, UNTRUSTED, lock, pin},
    verified_path::{file_identity_from_handle, is_reparse},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Globalization::{LCMAP_LOWERCASE, LCMapStringEx, LOCALE_NAME_INVARIANT},
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
};

const OBSERVE: &str = "共享 CLI 服务已请求退出，请等待正常退出后核对";

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    generation: String,
}

// Match Windows ntpath.normcase. Unicode full lowercasing can expand a
// letter or apply contextual rules, producing a different shutdown key.
fn maintenance_image(path: &str) -> Result<String> {
    let image = super::normalize_windows_path(path).context(UNTRUSTED)?;
    let source = image.encode_utf16().collect::<Vec<_>>();
    let map = |dest: *mut u16, capacity| {
        // SAFETY: the source is bounded to 32767 non-NUL UTF-16 units.
        // The first call queries the size, the second uses a distinct buffer.
        unsafe {
            LCMapStringEx(
                LOCALE_NAME_INVARIANT,
                LCMAP_LOWERCASE,
                source.as_ptr(),
                source.len() as i32,
                dest,
                capacity,
                ptr::null(),
                ptr::null(),
                0,
            )
        }
    };
    let length = map(ptr::null_mut(), 0);
    ensure!((1..=32767).contains(&length), UNTRUSTED);
    let mut mapped = vec![0; length as usize];
    ensure!(map(mapped.as_mut_ptr(), length) == length, UNTRUSTED);
    String::from_utf16(&mapped).context(UNTRUSTED)
}

impl Receipt {
    fn for_owner(owner: &CodexSocketOwner) -> Result<Self> {
        // Preserve json.dumps([pid, FILETIME, normcase(image)]) from the
        // existing Windows adapter, including spaces and ASCII escapes.
        let image = maintenance_image(&owner.image)?;
        let mut escaped = String::new();
        for unit in serde_json::to_string(&image)?.encode_utf16() {
            if unit < 127 {
                escaped.push(unit as u8 as char);
            } else {
                use std::fmt::Write;
                write!(&mut escaped, "\\u{unit:04x}")?;
            }
        }
        let bytes = format!("[{}, {}, {}]", owner.pid, owner.creation_token, escaped);
        Ok(Self {
            generation: format!("{:x}", Sha256::digest(bytes)),
        })
    }

    fn read(path: &Path, user: &PrivateUser) -> Result<Option<Self>> {
        let file = match File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && !is_reparse(&metadata)
                && metadata.len() <= 4096
                && file_identity_from_handle(&file, &metadata)?.links == 1,
            UNTRUSTED
        );
        user.verify_private(&file)?;
        let value: Self = serde_json::from_reader(file.take(4097)).context(UNTRUSTED)?;
        ensure!(
            value.generation.len() == 64
                && value
                    .generation
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            UNTRUSTED
        );
        Ok(Some(value))
    }
}

pub struct CodexMaintenance {
    user: PrivateUser,
    marker: PathBuf,
    receipt: Receipt,
    previous: Option<Receipt>,
    _native_lock: File,
    _maintenance_lock: File,
    _directories: [File; 3],
}

impl CodexMaintenance {
    pub fn acquire(home: &Path, owner: &CodexSocketOwner) -> Result<Self> {
        let user = PrivateUser::current()?;
        ensure!(
            owner.user_identity == format!("sid:{}", user.sid_string()),
            UNTRUSTED
        );
        let daemon = home.join("app-server-daemon");
        let state = pin(&daemon)?;
        let root = home.join("bridge-cli-maintenance");
        let private = user.create_private(&root, true)?;
        let maintenance = lock(&root.join("maintenance.lock"), true)?;
        let native = lock(&daemon.join("daemon.lock"), false)?;
        let windows = user.create_private(&root.join("windows"), true)?;
        let marker = root.join("windows/shutdown.json");
        let receipt = Receipt::for_owner(owner)?;
        let previous = Receipt::read(&marker, &user)?;
        ensure!(previous.as_ref() != Some(&receipt), OBSERVE);
        Ok(Self {
            user,
            marker,
            receipt,
            previous,
            _native_lock: native,
            _maintenance_lock: maintenance,
            _directories: [state, private, windows],
        })
    }

    pub fn record_shutdown(&self) -> Result<()> {
        ensure!(
            Receipt::read(&self.marker, &self.user)? == self.previous,
            OBSERVE
        );
        let temporary = self
            .marker
            .with_file_name(format!(".{}", uuid::Uuid::new_v4()));
        let mut file = self.user.create_private(&temporary, false)?;
        let write = (|| {
            serde_json::to_writer(&mut file, &self.receipt)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.marker)?;
            ensure!(
                Receipt::read(&self.marker, &self.user)?.as_ref() == Some(&self.receipt),
                UNTRUSTED
            );
            Ok(())
        })();
        if write.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        write
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_owner() -> Result<CodexSocketOwner> {
        let user = PrivateUser::current()?;
        Ok(CodexSocketOwner {
            pid: 12345,
            creation_token: "134001234567890123".into(),
            image: r"\\?\C:\测试\İΣΣ-🚘\Codex.EXE".into(),
            user_identity: format!("sid:{}", user.sid_string()),
        })
    }

    #[test]
    fn shutdown_generation_matches_windows_legacy_json_and_case_mapping() -> Result<()> {
        // Generated with the original Windows normcase + json.dumps formula.
        let mut owner = fixture_owner()?;
        assert_eq!(
            Receipt::for_owner(&owner)?.generation,
            "e97f5bf7c3a0c67574a96df7c71b30c3482a654273b87cf2816dee045daee5e6"
        );
        owner.image = "C:/Program Files/Codex/Codex.exe".into();
        assert_eq!(
            Receipt::for_owner(&owner)?.generation,
            "99f6a056ab8c97304f6dbb87e64f5338961dfdbfdb69fc63732b5288ea10f2cf"
        );
        owner.image = r"\\?\UNC\server\路径\codex.EXE".into();
        assert_eq!(
            Receipt::for_owner(&owner)?.generation,
            "30ae524941ce82bb09db283832e22d2d4629a5c70bea8aa57f92510766cc7b3f"
        );
        owner.image = r"C:\other\..\codex.exe".into();
        assert!(Receipt::for_owner(&owner).is_err());
        Ok(())
    }

    #[test]
    fn maintenance_excludes_other_writers_and_rejects_untrusted_records() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path();
        let mut owner = fixture_owner()?;
        let daemon = home.join("app-server-daemon");
        fs::create_dir(&daemon)?;
        File::create(daemon.join("daemon.lock"))?;
        let guard = CodexMaintenance::acquire(home, &owner)?;
        let marker = guard.marker.clone();
        let acquire_error = |owner: &CodexSocketOwner| {
            CodexMaintenance::acquire(home, owner)
                .err()
                .unwrap()
                .to_string()
        };
        assert_eq!(acquire_error(&owner), BUSY);
        guard.record_shutdown()?;
        assert!(guard.record_shutdown().is_err());
        drop(guard);
        assert_eq!(acquire_error(&owner), OBSERVE);

        owner.creation_token = "134001234567890124".into();
        let alias = home.join("alias");
        fs::hard_link(&marker, &alias)?;
        assert_eq!(acquire_error(&owner), UNTRUSTED);
        fs::remove_file(alias)?;
        CodexMaintenance::acquire(home, &owner)?.record_shutdown()?;
        assert_eq!(acquire_error(&owner), OBSERVE);

        // An ordinary inherited ACL must not be accepted as a private record.
        let body = fs::read(&marker)?;
        fs::remove_file(&marker)?;
        fs::write(&marker, body)?;
        assert_eq!(acquire_error(&owner), UNTRUSTED);
        Ok(())
    }
}
