//! Windows Codex lifecycle records share the same private SID and byte locks.
use crate::verified_path::{directory_identity, file_identity_from_handle, is_reparse};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0,
    },
    Security::{
        ACCESS_ALLOWED_ACE,
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT, SE_OBJECT_TYPE,
        },
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetSecurityDescriptorControl, IsValidAcl,
        OWNER_SECURITY_INFORMATION, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, LOCKFILE_EXCLUSIVE_LOCK,
        LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    },
    System::{
        IO::OVERLAPPED,
        Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

pub(crate) const UNTRUSTED: &str = "无法核验 CLI 维护目录或退出记录";
pub(crate) const BUSY: &str = "共享 CLI 服务正在维护，请稍后重新确认";

pub(crate) struct LaunchEnvironmentLock {
    handle: OwnedHandle,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl Drop for LaunchEnvironmentLock {
    fn drop(&mut self) {
        // SAFETY: this guard is constructed only after acquiring the mutex.
        unsafe {
            ReleaseMutex(self.handle.as_raw_handle());
        }
    }
}

pub(crate) struct PrivateUser {
    text: String,
    sid: *mut c_void,
}

impl PrivateUser {
    pub(crate) fn current() -> Result<Self> {
        let snapshot = crate::process_snapshot::process_snapshot_for_pid(std::process::id())?
            .context(UNTRUSTED)?;
        let wide = snapshot
            .user_sid
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let mut sid = ptr::null_mut();
        // SAFETY: the current process supplied this SID, and LocalFree owns the output.
        ensure!(
            unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) } != 0 && !sid.is_null(),
            UNTRUSTED
        );
        Ok(Self {
            text: snapshot.user_sid,
            sid,
        })
    }

    pub(crate) fn sid_string(&self) -> &str {
        &self.text
    }
}

impl Drop for PrivateUser {
    fn drop(&mut self) {
        // SAFETY: ConvertStringSidToSidW allocated this SID with LocalAlloc.
        unsafe {
            LocalFree(self.sid);
        }
    }
}

struct Descriptor(*mut c_void);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: both descriptor producers allocate with LocalAlloc.
        unsafe {
            LocalFree(self.0);
        }
    }
}

impl PrivateUser {
    pub(crate) fn create_pipe(
        &self,
        name: &str,
        first: bool,
    ) -> Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let descriptor = self.private_descriptor(false)?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        // SAFETY: Windows copies this private SID descriptor during creation;
        // both the attributes and LocalAlloc guard outlive the synchronous call.
        let pipe = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .max_instances(8)
                .create_with_security_attributes_raw(name, ptr::addr_of_mut!(attributes).cast())
        }?;
        self.verify_pipe(&pipe)?;
        Ok(pipe)
    }

    pub(crate) fn verify_pipe<T: AsRawHandle>(&self, pipe: &T) -> Result<()> {
        use std::os::windows::io::BorrowedHandle;
        // SAFETY: callers borrow live Tokio named-pipe handles. The duplicate
        // owns only a reference to that same kernel object, never the IOCP handle.
        let borrowed = unsafe { BorrowedHandle::borrow_raw(pipe.as_raw_handle()) };
        let file = File::from(borrowed.try_clone_to_owned()?);
        self.verify_private(&file)
    }

    fn private_descriptor(&self, directory: bool) -> Result<Descriptor> {
        let sid = &self.text;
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

    pub(crate) fn verify_private(&self, file: &File) -> Result<()> {
        self.verify_security(file.as_raw_handle(), SE_FILE_OBJECT)
    }

    pub(crate) fn lock_launch_environment(&self) -> Result<LaunchEnvironmentLock> {
        let descriptor = self.private_descriptor(false)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let name = format!("Global\\CodexMobileBridge.CodexLaunch.{}", self.text)
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        // SAFETY: Windows copies the name and descriptor during this call.
        let handle = unsafe { CreateMutexW(&attributes, 0, name.as_ptr()) };
        ensure!(!handle.is_null(), "无法锁定 Codex 普通启动登记");
        // SAFETY: a successful CreateMutexW returns one owned kernel handle.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        self.verify_security(handle.as_raw_handle(), SE_KERNEL_OBJECT)?;
        // An abandoned lock still requires the caller's durable intent checks.
        let acquired = unsafe { WaitForSingleObject(handle.as_raw_handle(), 2000) };
        ensure!(
            matches!(acquired, WAIT_OBJECT_0 | WAIT_ABANDONED),
            "Codex 普通启动登记正在变更，请稍后重试"
        );
        Ok(LaunchEnvironmentLock {
            handle,
            _thread: std::marker::PhantomData,
        })
    }

    fn verify_security(&self, handle: *mut c_void, object_type: SE_OBJECT_TYPE) -> Result<()> {
        let mut owner = ptr::null_mut();
        let mut acl = ptr::null_mut();
        let mut raw = ptr::null_mut();
        // SAFETY: owner and ACL borrow the returned descriptor. Its guard
        // outlives the checks of each Windows-validated ACE and SID.
        unsafe {
            let result = GetSecurityInfo(
                handle,
                object_type,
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

    pub(crate) fn create_private(&self, path: &Path, directory: bool) -> Result<File> {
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

pub(crate) fn pin(path: &Path) -> Result<File> {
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

pub(crate) fn lock(path: &Path, create: bool) -> Result<File> {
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
