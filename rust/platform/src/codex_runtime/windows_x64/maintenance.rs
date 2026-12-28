//! Share the maintenance locks and the per-home generation receipt with the
//! existing Windows adapter. A second shutdown signal can force an exit.
use super::{
    CodexSocketOwner, GetCurrentProcess, LocalFree, TokenSid, open_process_token, sid_to_string,
    token_user_sid,
};
use crate::verified_path::{directory_identity, file_identity_from_handle, is_reparse};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{self, File},
    io::{self, Read},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Globalization::{LCMAP_LOWERCASE, LCMapStringEx, LOCALE_NAME_INVARIANT},
    Security::{
        ACCESS_ALLOWED_ACE,
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
            SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetSecurityDescriptorControl, IsValidAcl,
        OWNER_SECURITY_INFORMATION, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, LOCKFILE_EXCLUSIVE_LOCK,
        LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    },
    System::IO::OVERLAPPED,
};

const UNTRUSTED: &str = "无法核验 CLI 维护目录或退出记录";
const BUSY: &str = "共享 CLI 服务正在维护，请稍后重新确认";
const OBSERVE: &str = "共享 CLI 服务已请求退出，请等待正常退出后核对";

struct Descriptor(*mut c_void);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: both descriptor producers allocate with LocalAlloc.
        unsafe {
            LocalFree(self.0);
        }
    }
}

impl TokenSid {
    fn private_descriptor(&self, directory: bool) -> Result<Descriptor> {
        let sid = sid_to_string(self.sid)?;
        let inherit = if directory { "OICI" } else { "" };
        let sddl = format!("O:{sid}D:P(A;{inherit};FA;;;{sid})");
        let wide = sddl.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut descriptor = ptr::null_mut();
        // SAFETY: the NUL-terminated SDDL and output pointer live through conversion.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        ensure!(ok != 0 && !descriptor.is_null(), UNTRUSTED);
        Ok(Descriptor(descriptor))
    }

    fn verify_private(&self, file: &File) -> Result<()> {
        let mut owner = ptr::null_mut();
        let mut acl = ptr::null_mut();
        let mut raw = ptr::null_mut();
        // SAFETY: owner and ACL borrow the returned descriptor. Its guard
        // outlives the checks of each Windows-validated ACE and SID.
        unsafe {
            let result = GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                ptr::null_mut(),
                &mut acl,
                ptr::null_mut(),
                &mut raw,
            );
            ensure!(result == 0 && !raw.is_null(), UNTRUSTED);
            let descriptor = Descriptor(raw);
            ensure!(
                !owner.is_null() && EqualSid(owner, self.sid) != 0,
                UNTRUSTED
            );
            let mut control = 0;
            let mut revision = 0;
            ensure!(
                GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) != 0
                    && control & SE_DACL_PROTECTED != 0
                    && !acl.is_null()
                    && IsValidAcl(acl) != 0,
                UNTRUSTED
            );
            let count = (*acl).AceCount;
            ensure!((1..=16).contains(&count), UNTRUSTED);
            for i in 0..count {
                let mut ace = ptr::null_mut();
                ensure!(
                    GetAce(acl, i.into(), &mut ace) != 0 && !ace.is_null(),
                    UNTRUSTED
                );
                let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
                ensure!(
                    (*allowed).Header.AceType == 0 && (*allowed).Header.AceSize >= 16,
                    UNTRUSTED
                );
                let sid = ptr::addr_of_mut!((*allowed).SidStart).cast();
                ensure!(EqualSid(sid, self.sid) != 0, UNTRUSTED);
            }
        }
        Ok(())
    }

    fn create_private(&self, path: &Path, directory: bool) -> Result<File> {
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let descriptor = self.private_descriptor(directory)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        // SAFETY: name and descriptor live through this synchronous call.
        // Only a successful CREATE_NEW handle is adopted.
        let file = if directory {
            if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } == 0 {
                let error = io::Error::last_os_error();
                ensure!(error.kind() == io::ErrorKind::AlreadyExists, UNTRUSTED);
            }
            pin(path)?
        } else {
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    &attributes,
                    CREATE_NEW,
                    FILE_FLAG_OPEN_REPARSE_POINT,
                    ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error().into());
            }
            unsafe { File::from_raw_handle(handle) }
        };
        self.verify_private(&file)?;
        Ok(file)
    }
}

fn pin(path: &Path) -> Result<File> {
    let id = directory_identity(path)?;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    ensure!(
        !is_reparse(&file.metadata()?) && directory_identity(path)? == id,
        UNTRUSTED
    );
    Ok(file)
}

fn lock(path: &Path, create: bool) -> Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(create)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && !is_reparse(&metadata)
            && file_identity_from_handle(&file, &metadata)?.links == 1,
        UNTRUSTED
    );
    // Match the first byte of the native lock even when the file is empty.
    // SAFETY: this synchronous handle owns the lock until it closes.
    let mut offset = OVERLAPPED::default();
    let acquired = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut offset,
        )
    };
    ensure!(acquired != 0, BUSY);
    Ok(file)
}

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

    fn read(path: &Path, user: &TokenSid) -> Result<Option<Self>> {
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
    user: TokenSid,
    marker: PathBuf,
    receipt: Receipt,
    previous: Option<Receipt>,
    _native_lock: File,
    _maintenance_lock: File,
    _directories: [File; 3],
}

impl CodexMaintenance {
    pub fn acquire(home: &Path, owner: &CodexSocketOwner) -> Result<Self> {
        let token = open_process_token(unsafe { GetCurrentProcess() })?;
        let user = token_user_sid(token.0)?;
        ensure!(
            owner.user_identity == format!("sid:{}", sid_to_string(user.sid)?),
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
        let token = open_process_token(unsafe { GetCurrentProcess() })?;
        let user = token_user_sid(token.0)?;
        Ok(CodexSocketOwner {
            pid: 12345,
            creation_token: "134001234567890123".into(),
            image: r"\\?\C:\测试\İΣΣ-🚘\Codex.EXE".into(),
            user_identity: format!("sid:{}", sid_to_string(user.sid)?),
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
