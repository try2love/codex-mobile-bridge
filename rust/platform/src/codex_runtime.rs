use std::io;
use std::path::Path;

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalDirectoryIdentity {
    pub canonical_path: String,
    pub object_id: String,
}

pub fn inspect_local_directory(path: &Path) -> io::Result<LocalDirectoryIdentity> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        windows_x64::inspect_local_directory(path)
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if !path.is_absolute()
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path must be absolute and canonical",
            ));
        }
        let metadata = std::fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory must not be a symbolic link",
            ));
        }
        let canonical = path.canonicalize()?;
        let canonical_path = canonical.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path is not valid UTF-8",
            )
        })?;
        let handle = std::fs::File::open(&canonical)?;
        let opened = handle.metadata()?;
        if !opened.is_dir() || opened.dev() != metadata.dev() || opened.ino() != metadata.ino() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory changed while its identity was checked",
            ));
        }
        Ok(LocalDirectoryIdentity {
            canonical_path: canonical_path.to_owned(),
            object_id: format!("unix:{:x}:{:x}", opened.dev(), opened.ino()),
        })
    }

    #[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "stable local directory identity is unavailable on this target",
        ))
    }
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
const MAX_SOCKET_PATH: usize = 108;

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn socket_address_bytes(path: &str) -> Option<[u8; MAX_SOCKET_PATH]> {
    let normalized = normalize_windows_path(path)?;
    let bytes = normalized.as_bytes();
    if bytes.is_empty() || bytes.len() >= MAX_SOCKET_PATH {
        return None;
    }
    let mut address = [0u8; MAX_SOCKET_PATH];
    address[..bytes.len()].copy_from_slice(bytes);
    Some(address)
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn normalize_windows_path(path: &str) -> Option<String> {
    if path.is_empty()
        || path.trim() != path
        || path.chars().any(char::is_control)
        || path.encode_utf16().count() > 32_767
    {
        return None;
    }
    let mut path = path.replace('/', "\\");
    if starts_with_ascii_case(&path, "\\\\?\\UNC\\") {
        path = format!("\\\\{}", &path[8..]);
    } else if path.starts_with("\\\\?\\") {
        path = path[4..].to_string();
    }
    if path.starts_with("\\\\.\\") || path.starts_with("\\??\\") {
        return None;
    }
    let bytes = path.as_bytes();
    let components = if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'\\'
    {
        let rest = &path[3..];
        if !valid_path_components(rest, false) {
            return None;
        }
        return Some(path);
    } else {
        path.strip_prefix("\\\\")?
    };
    if components.starts_with('\\') {
        return None;
    }
    let mut parts = components.split('\\');
    let server = parts.next()?;
    let share = parts.next()?;
    if !valid_path_component(server) || !valid_path_component(share) {
        return None;
    }
    let remaining = parts.collect::<Vec<_>>().join("\\");
    if !valid_path_components(&remaining, true) {
        return None;
    }
    Some(path)
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn valid_path_components(path: &str, allow_empty: bool) -> bool {
    if path.is_empty() {
        return allow_empty;
    }
    path.split('\\').all(valid_path_component)
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn valid_path_component(component: &str) -> bool {
    !component.is_empty()
        && component != "."
        && component != ".."
        && !component.ends_with([' ', '.'])
        && !component.chars().any(|character| {
            character.is_control() || matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn starts_with_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|value_prefix| value_prefix.eq_ignore_ascii_case(prefix))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodexDaemonGeneration {
    pub pid: u32,
    pub creation_token: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodexSocketOwner {
    pub pid: u32,
    pub creation_token: String,
    pub image: String,
    pub user_identity: String,
}

#[cfg(target_os = "linux")]
pub fn inspect_linux_codex_socket_owner(
    socket_path: &Path,
    selected_executable: &Path,
) -> io::Result<CodexSocketOwner> {
    use std::os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        io::AsRawFd,
        net::UnixStream,
    };

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct DirectoryIdentity {
        path: std::path::PathBuf,
        device: u64,
        inode: u64,
        uid: u32,
        mode: u32,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct LinkIdentity {
        device: u64,
        inode: u64,
        uid: u32,
        mode: u32,
        target: std::path::PathBuf,
        parent: DirectoryIdentity,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct SocketIdentity {
        path: std::path::PathBuf,
        device: u64,
        inode: u64,
        uid: u32,
        mode: u32,
        parent: DirectoryIdentity,
        link: Option<LinkIdentity>,
    }

    fn private_directory_identity(path: &Path, current_uid: u32) -> io::Result<DirectoryIdentity> {
        let metadata = std::fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket parent must be a non-linked directory",
            ));
        }
        let canonical = path.canonicalize()?;
        if canonical != path {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket parent is not canonical",
            ));
        }
        if metadata.uid() != current_uid || metadata.mode() & 0o022 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket parent must be owned by the current user and not group/world-writable",
            ));
        }
        Ok(DirectoryIdentity {
            path: canonical,
            device: metadata.dev(),
            inode: metadata.ino(),
            uid: metadata.uid(),
            mode: metadata.mode(),
        })
    }

    fn socket_identity(path: &Path) -> io::Result<SocketIdentity> {
        if !path.is_absolute()
            || path
                .components()
                .any(|component| component == std::path::Component::ParentDir)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex socket path must be absolute and canonical",
            ));
        }
        let current_uid = unsafe { libc::geteuid() };
        let locator_parent_path = path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex socket parent is missing",
            )
        })?;
        let locator_parent = private_directory_identity(locator_parent_path, current_uid)?;
        let locator = std::fs::symlink_metadata(path)?;
        let (target_path, link) = if locator.file_type().is_symlink() {
            if path.file_name() != Some(std::ffi::OsStr::new("app-server-control.sock"))
                || locator.uid() != current_uid
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Codex socket link must be the current user's control link",
                ));
            }
            let target_path = path.canonicalize()?;
            let link = LinkIdentity {
                device: locator.dev(),
                inode: locator.ino(),
                uid: locator.uid(),
                mode: locator.mode(),
                target: target_path.clone(),
                parent: locator_parent,
            };
            (target_path, Some(link))
        } else {
            if !locator.file_type().is_socket() || path.canonicalize()? != path {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Codex control endpoint must be a canonical Unix socket or private control link",
                ));
            }
            (path.to_path_buf(), None)
        };
        let metadata = std::fs::symlink_metadata(&target_path)?;
        if metadata.file_type().is_symlink()
            || !metadata.file_type().is_socket()
            || metadata.uid() != current_uid
            || metadata.mode() & 0o077 != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex control target must be a private current-user Unix socket",
            ));
        }
        let target_parent_path = target_path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex control target parent is missing",
            )
        })?;
        let parent = private_directory_identity(target_parent_path, current_uid)?;
        Ok(SocketIdentity {
            path: target_path,
            device: metadata.dev(),
            inode: metadata.ino(),
            uid: metadata.uid(),
            mode: metadata.mode(),
            parent,
            link,
        })
    }

    fn peer_credentials(stream: &UnixStream) -> io::Result<(u32, u32)> {
        let mut credentials = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut credentials as *mut libc::ucred).cast(),
                &mut length,
            )
        };
        if result != 0 || length as usize != std::mem::size_of::<libc::ucred>() {
            return Err(io::Error::last_os_error());
        }
        if credentials.pid <= 0 {
            return Err(io::Error::other("Codex socket peer PID is invalid"));
        }
        Ok((credentials.pid as u32, credentials.uid))
    }

    fn process_start_token(pid: u32) -> io::Result<String> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let closing = text
            .rfind(')')
            .ok_or_else(|| io::Error::other("Codex daemon process stat record is malformed"))?;
        let fields = text[closing + 1..].split_whitespace().collect::<Vec<_>>();
        let token = fields
            .get(19)
            .copied()
            .ok_or_else(|| io::Error::other("Codex daemon process start token is missing"))?;
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(io::Error::other(
                "Codex daemon process start token is invalid",
            ));
        }
        Ok(token.to_owned())
    }

    fn process_uids(pid: u32) -> io::Result<[u32; 4]> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
        let line = text
            .lines()
            .find(|line| line.starts_with("Uid:"))
            .ok_or_else(|| io::Error::other("Codex daemon process UID is missing"))?;
        let values = line
            .strip_prefix("Uid:")
            .ok_or_else(|| io::Error::other("Codex daemon process UID is invalid"))?
            .split_whitespace()
            .map(|value| {
                value
                    .parse::<u32>()
                    .map_err(|_| io::Error::other("Codex daemon process UID is invalid"))
            })
            .collect::<io::Result<Vec<_>>>()?;
        values
            .try_into()
            .map_err(|_| io::Error::other("Codex daemon process UID record is incomplete"))
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct ProcessIdentity {
        image: std::path::PathBuf,
        image_device: u64,
        image_inode: u64,
        start_token: String,
        uids: [u32; 4],
    }

    fn process_identity(pid: u32) -> io::Result<ProcessIdentity> {
        let start_before = process_start_token(pid)?;
        let uids = process_uids(pid)?;
        let image_path = std::fs::canonicalize(format!("/proc/{pid}/exe"))?;
        let image_metadata = std::fs::metadata(format!("/proc/{pid}/exe"))?;
        let start_after = process_start_token(pid)?;
        if start_before != start_after || process_uids(pid)? != uids {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon process identity changed during inspection",
            ));
        }
        Ok(ProcessIdentity {
            image: image_path,
            image_device: image_metadata.dev(),
            image_inode: image_metadata.ino(),
            start_token: start_after,
            uids,
        })
    }

    let socket_before = socket_identity(socket_path)?;
    let selected = selected_executable.canonicalize()?;
    let selected_metadata = selected.metadata()?;
    let current_uid = unsafe { libc::geteuid() };
    if !selected_metadata.is_file()
        || selected_metadata.permissions().mode() & 0o111 == 0
        || (selected_metadata.uid() != current_uid && selected_metadata.uid() != 0)
        || selected_metadata.mode() & 0o022 != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "selected Codex executable must be a trusted regular executable",
        ));
    }
    let stream = UnixStream::connect(&socket_before.path)?;
    let (pid, uid) = peer_credentials(&stream)?;
    if uid != current_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Codex daemon belongs to another Unix user",
        ));
    }
    let process_before = process_identity(pid)?;
    if process_before.image != selected
        || process_before.image_device != selected_metadata.dev()
        || process_before.image_inode != selected_metadata.ino()
        || process_before
            .uids
            .iter()
            .any(|process_uid| *process_uid != uid)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Codex daemon process does not match the selected executable or user",
        ));
    }
    let process_after = process_identity(pid)?;
    if process_before != process_after {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Codex daemon process identity changed during inspection",
        ));
    }
    let socket_after = socket_identity(socket_path)?;
    if socket_before != socket_after {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Codex socket identity changed during inspection",
        ));
    }
    Ok(CodexSocketOwner {
        pid,
        creation_token: process_after.start_token,
        image: selected.to_string_lossy().into_owned(),
        user_identity: format!("uid:{uid}"),
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows_x64 {
    use super::{
        CodexDaemonGeneration, CodexSocketOwner, LocalDirectoryIdentity, MAX_SOCKET_PATH,
        normalize_windows_path, socket_address_bytes, starts_with_ascii_case,
        valid_path_components,
    };
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::io;
    use std::mem::MaybeUninit;
    use std::path::Path;
    use std::ptr;

    type Socket = usize;
    type Bool = i32;
    type Dword = u32;

    const AF_UNIX: i32 = 1;
    const SOCK_STREAM: i32 = 1;
    const FIONBIO: i32 = 0x8004_667e_u32 as i32;
    const WSAEWOULDBLOCK: i32 = 10035;
    const WSAEINPROGRESS: i32 = 10036;
    const WSAEALREADY: i32 = 10037;
    const INVALID_SOCKET: Socket = Socket::MAX;
    const SOCKET_ERROR: i32 = -1;
    const SIO_AF_UNIX_GETPEERPID: Dword = 0x5800_0100;
    const CONNECT_TIMEOUT_SECONDS: i32 = 1;
    const CONNECT_TIMEOUT_MICROSECONDS: i32 = 0;
    const PROCESS_QUERY_LIMITED_INFORMATION: Dword = 0x1000;
    const PROCESS_VM_READ: Dword = 0x0010;
    const SYNCHRONIZE: Dword = 0x0010_0000;
    const TOKEN_QUERY: Dword = 0x0008;
    const TOKEN_USER: i32 = 1;
    const WAIT_TIMEOUT: Dword = 258;
    const STILL_ACTIVE: Dword = 259;
    const FILE_READ_ATTRIBUTES: Dword = 0x0080;
    const FILE_SHARE_ALL: Dword = 0x0000_0007;
    const OPEN_EXISTING: Dword = 3;
    const FILE_ATTRIBUTE_NORMAL: Dword = 0x0000_0080;
    const FILE_ATTRIBUTE_DIRECTORY: Dword = 0x0000_0010;
    const FILE_ATTRIBUTE_REPARSE_POINT: Dword = 0x0000_0400;
    const FILE_FLAG_OPEN_REPARSE_POINT: Dword = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: Dword = 0x0200_0000;
    const FILE_NAME_NORMALIZED: Dword = 0x0000_0000;
    const VOLUME_NAME_DOS: Dword = 0x0000_0000;
    const SID_TEXT_LIMIT: usize = 256;
    const MAX_ENVIRONMENT_BYTES: usize = 1024 * 1024;
    const MAX_ENVIRONMENT_VARIABLES: usize = 32;
    const MAX_ENVIRONMENT_NAME_LENGTH: usize = 256;
    const PAGE_SIZE: usize = 4096;

    #[repr(C)]
    struct SockAddrUn {
        family: u16,
        path: [u8; MAX_SOCKET_PATH],
    }

    #[repr(C)]
    struct FdSet {
        count: u32,
        sockets: [Socket; 64],
    }

    #[repr(C)]
    struct TimeVal {
        seconds: i32,
        microseconds: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime {
        low: Dword,
        high: Dword,
    }

    #[repr(C)]
    struct ByHandleFileInformation {
        attributes: Dword,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: Dword,
        file_size_high: Dword,
        file_size_low: Dword,
        number_of_links: Dword,
        file_index_high: Dword,
        file_index_low: Dword,
    }

    #[repr(C)]
    struct TokenUser {
        sid: *mut c_void,
        attributes: Dword,
    }

    #[repr(C)]
    struct ProcessBasicInformation {
        _exit_status: i32,
        _padding: u32,
        peb_base_address: *mut c_void,
        _affinity_mask: usize,
        _base_priority: i32,
        _padding_2: u32,
        _unique_process_id: usize,
        _inherited_from_unique_process_id: usize,
    }

    #[repr(C, align(8))]
    struct WsaDataStorage([u8; 512]);

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAStartup(version: u16, data: *mut c_void) -> i32;
        fn WSACleanup() -> i32;
        fn WSAGetLastError() -> i32;
        fn socket(af: i32, kind: i32, protocol: i32) -> Socket;
        fn closesocket(socket: Socket) -> i32;
        fn ioctlsocket(socket: Socket, command: i32, argument: *mut u32) -> i32;
        fn connect(socket: Socket, address: *const c_void, address_len: i32) -> i32;
        fn select(
            ignored: i32,
            read_set: *mut FdSet,
            write_set: *mut FdSet,
            exception_set: *mut FdSet,
            timeout: *const TimeVal,
        ) -> i32;
        fn getsockopt(
            socket: Socket,
            level: i32,
            option: i32,
            value: *mut u8,
            value_len: *mut i32,
        ) -> i32;
        fn WSAIoctl(
            socket: Socket,
            control_code: Dword,
            input: *mut c_void,
            input_len: Dword,
            output: *mut c_void,
            output_len: Dword,
            bytes_returned: *mut Dword,
            overlapped: *mut c_void,
            completion_routine: *mut c_void,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CloseHandle(handle: *mut c_void) -> Bool;
        fn GetCurrentProcess() -> *mut c_void;
        fn GetLastError() -> Dword;
        fn GetFileInformationByHandle(
            handle: *mut c_void,
            information: *mut ByHandleFileInformation,
        ) -> Bool;
        fn OpenProcess(access: Dword, inherit: Bool, process_id: Dword) -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> Bool;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: Dword,
            image_name: *mut u16,
            size: *mut Dword,
        ) -> Bool;
        fn GetExitCodeProcess(process: *mut c_void, exit_code: *mut Dword) -> Bool;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: Dword) -> Dword;
        fn ReadProcessMemory(
            process: *mut c_void,
            base_address: *const c_void,
            buffer: *mut c_void,
            size: usize,
            bytes_read: *mut usize,
        ) -> Bool;
        fn CreateFileW(
            name: *const u16,
            access: Dword,
            share_mode: Dword,
            security_attributes: *mut c_void,
            creation_disposition: Dword,
            flags: Dword,
            template: *mut c_void,
        ) -> *mut c_void;
        fn GetFinalPathNameByHandleW(
            handle: *mut c_void,
            path: *mut u16,
            path_size: Dword,
            flags: Dword,
        ) -> Dword;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn CompareStringOrdinal(
            first: *const u16,
            first_length: i32,
            second: *const u16,
            second_length: i32,
            ignore_case: Bool,
        ) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: *mut c_void, access: Dword, token: *mut *mut c_void) -> Bool;
        fn GetTokenInformation(
            token: *mut c_void,
            information_class: i32,
            information: *mut c_void,
            information_length: Dword,
            return_length: *mut Dword,
        ) -> Bool;
        fn EqualSid(first: *mut c_void, second: *mut c_void) -> Bool;
        fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> Bool;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process: *mut c_void,
            information_class: Dword,
            information: *mut c_void,
            information_length: Dword,
            return_length: *mut Dword,
        ) -> i32;
    }

    struct WsaGuard;

    impl WsaGuard {
        fn start() -> io::Result<Self> {
            let mut data = WsaDataStorage([0; 512]);
            let result = unsafe { WSAStartup(0x0202, data.0.as_mut_ptr().cast()) };
            if result != 0 {
                return Err(winsock_error("Winsock initialization failed", result));
            }
            Ok(Self)
        }
    }

    impl Drop for WsaGuard {
        fn drop(&mut self) {
            unsafe {
                WSACleanup();
            }
        }
    }

    struct SocketGuard(Socket);

    impl Drop for SocketGuard {
        fn drop(&mut self) {
            unsafe {
                closesocket(self.0);
            }
        }
    }

    struct HandleGuard(*mut c_void);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    struct TokenHandle(*mut c_void);

    impl Drop for TokenHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    struct TokenSid {
        _storage: Vec<u64>,
        sid: *mut c_void,
    }

    #[derive(Eq, PartialEq)]
    struct SocketParentIdentity {
        volume_serial: u32,
        file_index: u64,
    }

    fn windows_error(message: &str, code: Dword) -> io::Error {
        io::Error::other(format!("{message} (Windows error {code})"))
    }

    fn winsock_error(message: &str, code: i32) -> io::Error {
        io::Error::other(format!("{message} (Winsock error {code})"))
    }

    fn last_winsock_error(message: &str) -> io::Error {
        let code = unsafe { WSAGetLastError() };
        winsock_error(message, code)
    }

    fn last_windows_error(message: &str) -> io::Error {
        let code = unsafe { GetLastError() };
        windows_error(message, code)
    }

    fn checked_expected_generation(generation: &CodexDaemonGeneration) -> io::Result<u64> {
        if generation.pid == 0
            || generation.creation_token.is_empty()
            || generation.creation_token.len() > 20
            || !generation
                .creation_token
                .bytes()
                .all(|byte| byte.is_ascii_digit())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex daemon generation is invalid",
            ));
        }
        let token = generation.creation_token.parse::<u64>().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "Codex birth token is invalid")
        })?;
        if token == 0 || token.to_string() != generation.creation_token {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex birth token is invalid",
            ));
        }
        Ok(token)
    }

    fn validate_socket_parent(socket_path: &Path) -> io::Result<SocketParentIdentity> {
        let parent = socket_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Codex socket parent path is missing",
                )
            })?;
        let parent_text = parent.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex socket parent path is not valid UTF-8",
            )
        })?;
        let wide = wide_path(parent_text)?;
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_ALL,
                ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        if handle as isize == -1 {
            return Err(last_windows_error(
                "Codex socket parent could not be opened",
            ));
        }
        let handle = HandleGuard(handle);
        let mut information = MaybeUninit::<ByHandleFileInformation>::uninit();
        if unsafe { GetFileInformationByHandle(handle.0, information.as_mut_ptr()) } == 0 {
            return Err(last_windows_error(
                "Codex socket parent identity is unavailable",
            ));
        }
        let information = unsafe { information.assume_init() };
        if information.attributes & FILE_ATTRIBUTE_DIRECTORY == 0
            || information.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket parent is not a trusted directory",
            ));
        }
        let final_parent = final_path_by_handle(handle.0)?;
        if !paths_equal(parent_text, &final_parent)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket parent path is not canonical",
            ));
        }
        Ok(SocketParentIdentity {
            volume_serial: information.volume_serial_number,
            file_index: (u64::from(information.file_index_high) << 32)
                | u64::from(information.file_index_low),
        })
    }

    pub(super) fn inspect_local_directory(path: &Path) -> io::Result<LocalDirectoryIdentity> {
        let path_text = path.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path is not valid UTF-8",
            )
        })?;
        let normalized = normalize_windows_directory_path(path_text).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path must be a local absolute path",
            )
        })?;
        // A same-volume backup can push a previously short subtree past
        // MAX_PATH. Only extend a validated, absolute local drive path.
        let mut wide: Vec<u16> = normalized.encode_utf16().collect();
        if wide.len() >= 260 {
            wide.splice(..0, r"\\?\".encode_utf16());
        }
        wide.push(0);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_ALL,
                ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        if handle as isize == -1 {
            return Err(last_windows_error("directory could not be opened"));
        }
        let handle = HandleGuard(handle);
        let mut information = MaybeUninit::<ByHandleFileInformation>::uninit();
        if unsafe { GetFileInformationByHandle(handle.0, information.as_mut_ptr()) } == 0 {
            return Err(last_windows_error("directory identity is unavailable"));
        }
        let information = unsafe { information.assume_init() };
        if information.attributes & FILE_ATTRIBUTE_DIRECTORY == 0
            || information.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory must not be a reparse point",
            ));
        }
        let canonical_path = normalize_windows_directory_path(&final_path_by_handle(handle.0)?)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory did not resolve to a local canonical path",
                )
            })?;
        let file_index =
            (u64::from(information.file_index_high) << 32) | u64::from(information.file_index_low);
        Ok(LocalDirectoryIdentity {
            canonical_path,
            object_id: format!(
                "windows:{:08x}:{file_index:016x}",
                information.volume_serial_number
            ),
        })
    }

    fn connect_timeout() -> TimeVal {
        TimeVal {
            seconds: CONNECT_TIMEOUT_SECONDS,
            microseconds: CONNECT_TIMEOUT_MICROSECONDS,
        }
    }

    fn connect_existing(socket_path: &Path) -> io::Result<(WsaGuard, SocketGuard)> {
        let path_text = socket_path.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex socket path is not valid UTF-8",
            )
        })?;
        let mut address = SockAddrUn {
            family: AF_UNIX as u16,
            path: socket_address_bytes(path_text).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Codex socket path is invalid or too long",
                )
            })?,
        };
        let winsock = WsaGuard::start()?;
        let socket = unsafe { socket(AF_UNIX, SOCK_STREAM, 0) };
        if socket == INVALID_SOCKET {
            return Err(last_winsock_error("Codex socket creation failed"));
        }
        let socket = SocketGuard(socket);
        let mut nonblocking = 1u32;
        if unsafe { ioctlsocket(socket.0, FIONBIO, &mut nonblocking) } == SOCKET_ERROR {
            return Err(last_winsock_error("Codex socket nonblocking mode failed"));
        }
        let result = unsafe {
            connect(
                socket.0,
                (&mut address as *mut SockAddrUn).cast(),
                std::mem::size_of::<SockAddrUn>() as i32,
            )
        };
        if result == SOCKET_ERROR {
            let code = unsafe { WSAGetLastError() };
            if !matches!(code, WSAEWOULDBLOCK | WSAEINPROGRESS | WSAEALREADY) {
                return Err(winsock_error("Codex socket connection failed", code));
            }
            let mut write_set = socket_set(socket.0);
            let mut exception_set = socket_set(socket.0);
            let timeout = connect_timeout();
            let selected = unsafe {
                select(
                    0,
                    ptr::null_mut(),
                    &mut write_set,
                    &mut exception_set,
                    &timeout,
                )
            };
            if selected == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Codex socket connection timed out",
                ));
            }
            if selected == SOCKET_ERROR {
                return Err(last_winsock_error("Codex socket connection wait failed"));
            }
            if !set_contains(&write_set, socket.0) && !set_contains(&exception_set, socket.0) {
                return Err(io::Error::other(
                    "Codex socket connection readiness could not be verified",
                ));
            }
            let mut socket_error = 0i32;
            let mut socket_error_length = std::mem::size_of::<i32>() as i32;
            if unsafe {
                getsockopt(
                    socket.0,
                    0xffff,
                    0x1007,
                    (&mut socket_error as *mut i32).cast(),
                    &mut socket_error_length,
                )
            } == SOCKET_ERROR
            {
                return Err(last_winsock_error("Codex socket connection status failed"));
            }
            if socket_error != 0 {
                return Err(winsock_error(
                    "Codex socket connection was rejected",
                    socket_error,
                ));
            }
        }
        Ok((winsock, socket))
    }

    fn socket_set(socket: Socket) -> FdSet {
        let mut sockets = [0; 64];
        sockets[0] = socket;
        FdSet { count: 1, sockets }
    }

    fn set_contains(set: &FdSet, socket: Socket) -> bool {
        let count = (set.count as usize).min(set.sockets.len());
        set.sockets[..count].contains(&socket)
    }

    fn peer_pid(socket: Socket) -> io::Result<u32> {
        let mut pid = 0u32;
        let mut bytes_returned = 0u32;
        let result = unsafe {
            WSAIoctl(
                socket,
                SIO_AF_UNIX_GETPEERPID,
                ptr::null_mut(),
                0,
                (&mut pid as *mut u32).cast(),
                std::mem::size_of::<u32>() as Dword,
                &mut bytes_returned,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if result == SOCKET_ERROR {
            return Err(last_winsock_error(
                "Codex socket peer PID could not be verified",
            ));
        }
        if pid == 0 || !matches!(bytes_returned, 0 | 4) {
            return Err(io::Error::other(
                "Codex socket peer PID response is invalid",
            ));
        }
        Ok(pid)
    }

    fn process_creation_token(process: *mut c_void) -> io::Result<u64> {
        let mut creation = MaybeUninit::<FileTime>::uninit();
        let mut exit = MaybeUninit::<FileTime>::uninit();
        let mut kernel = MaybeUninit::<FileTime>::uninit();
        let mut user = MaybeUninit::<FileTime>::uninit();
        if unsafe {
            GetProcessTimes(
                process,
                creation.as_mut_ptr(),
                exit.as_mut_ptr(),
                kernel.as_mut_ptr(),
                user.as_mut_ptr(),
            )
        } == 0
        {
            return Err(last_windows_error(
                "Codex daemon birth token is unavailable",
            ));
        }
        let creation = unsafe { creation.assume_init() };
        let token = (u64::from(creation.high) << 32) | u64::from(creation.low);
        if token == 0 {
            return Err(io::Error::other("Codex daemon birth token is invalid"));
        }
        Ok(token)
    }

    fn ensure_process_running(process: *mut c_void) -> io::Result<()> {
        let wait = unsafe { WaitForSingleObject(process, 0) };
        if wait != WAIT_TIMEOUT {
            return Err(io::Error::other(format!(
                "Codex daemon is not running (wait result {wait})"
            )));
        }
        let mut exit_code = 0;
        if unsafe { GetExitCodeProcess(process, &mut exit_code) } == 0 {
            return Err(last_windows_error("Codex daemon liveness is unavailable"));
        }
        if exit_code != STILL_ACTIVE {
            return Err(io::Error::other("Codex daemon has exited"));
        }
        Ok(())
    }

    fn wide_path(path: &str) -> io::Result<Vec<u16>> {
        if normalize_windows_path(path).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex executable path is not canonical and absolute",
            ));
        }
        Ok(path.encode_utf16().chain(std::iter::once(0)).collect())
    }

    fn normalize_windows_directory_path(path: &str) -> Option<String> {
        if path.is_empty()
            || path.trim() != path
            || path.chars().any(char::is_control)
            || path.encode_utf16().count() > 32_767
        {
            return None;
        }
        let mut path = path.replace('/', "\\");
        if starts_with_ascii_case(&path, "\\\\?\\UNC\\") {
            return None;
        }
        if starts_with_ascii_case(&path, "\\\\?\\") {
            path = path[4..].to_owned();
        }
        let bytes = path.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || bytes[2] != b'\\'
        {
            return None;
        }
        let rest = &path[3..];
        if !rest.is_empty() && !valid_path_components(rest, false) {
            return None;
        }
        Some(path)
    }

    fn final_path_by_name(path: &str) -> io::Result<String> {
        let wide = wide_path(path)?;
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_ALL,
                ptr::null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if handle as isize == -1 {
            return Err(last_windows_error(
                "Codex executable path could not be opened",
            ));
        }
        let handle = HandleGuard(handle);
        final_path_by_handle(handle.0)
    }

    fn final_path_by_handle(handle: *mut c_void) -> io::Result<String> {
        let mut buffer = vec![0u16; 32_768];
        let length = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                buffer.as_mut_ptr(),
                buffer.len() as Dword,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        };
        if length == 0 || length as usize >= buffer.len() {
            return Err(last_windows_error(
                "Codex executable canonical path is unavailable",
            ));
        }
        String::from_utf16(&buffer[..length as usize])
            .map_err(|_| io::Error::other("Codex executable canonical path is invalid"))
    }

    fn process_image_path(process: *mut c_void) -> io::Result<String> {
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as Dword;
        if unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) } == 0
        {
            return Err(last_windows_error("Codex daemon executable is unavailable"));
        }
        if length == 0 || length as usize >= buffer.len() {
            return Err(io::Error::other(
                "Codex daemon executable path has an invalid length",
            ));
        }
        String::from_utf16(&buffer[..length as usize])
            .map_err(|_| io::Error::other("Codex daemon executable path is invalid"))
    }

    fn paths_equal(first: &str, second: &str) -> io::Result<bool> {
        let first = normalize_windows_path(first)
            .ok_or_else(|| io::Error::other("Codex executable path normalization failed"))?;
        let second = normalize_windows_path(second)
            .ok_or_else(|| io::Error::other("Codex executable path normalization failed"))?;
        let first: Vec<u16> = first.encode_utf16().collect();
        let second: Vec<u16> = second.encode_utf16().collect();
        let result = unsafe {
            CompareStringOrdinal(
                first.as_ptr(),
                first.len() as i32,
                second.as_ptr(),
                second.len() as i32,
                1,
            )
        };
        if result == 0 {
            return Err(last_windows_error(
                "Codex executable path comparison failed",
            ));
        }
        Ok(result == 2)
    }

    fn current_user_sid(process: *mut c_void) -> io::Result<String> {
        let target_token = open_process_token(process)?;
        let current_token = open_process_token(unsafe { GetCurrentProcess() })?;
        let target_sid = token_user_sid(target_token.0)?;
        let current_sid = token_user_sid(current_token.0)?;
        if unsafe { EqualSid(target_sid.sid, current_sid.sid) } == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon belongs to another Windows user",
            ));
        }
        sid_to_string(target_sid.sid).map(|sid| format!("sid:{sid}"))
    }

    fn open_process_token(process: *mut c_void) -> io::Result<TokenHandle> {
        let mut token = ptr::null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(last_windows_error("Codex process token is unavailable"));
        }
        if token.is_null() {
            return Err(io::Error::other("Codex process token is invalid"));
        }
        Ok(TokenHandle(token))
    }

    fn token_user_sid(token: *mut c_void) -> io::Result<TokenSid> {
        let mut required = 0u32;
        unsafe {
            GetTokenInformation(token, TOKEN_USER, ptr::null_mut(), 0, &mut required);
        }
        if required == 0 || required > 4096 {
            return Err(io::Error::other(
                "Codex process user identity size is invalid",
            ));
        }
        let words = (required as usize).div_ceil(std::mem::size_of::<u64>());
        let mut storage = vec![0u64; words];
        let mut returned = 0u32;
        if unsafe {
            GetTokenInformation(
                token,
                TOKEN_USER,
                storage.as_mut_ptr().cast(),
                required,
                &mut returned,
            )
        } == 0
        {
            return Err(last_windows_error(
                "Codex process user identity is unavailable",
            ));
        }
        if returned < std::mem::size_of::<TokenUser>() as Dword {
            return Err(io::Error::other(
                "Codex process user identity response is invalid",
            ));
        }
        let user = unsafe { &*(storage.as_ptr().cast::<TokenUser>()) };
        if user.sid.is_null() {
            return Err(io::Error::other("Codex process user SID is invalid"));
        }
        Ok(TokenSid {
            _storage: storage,
            sid: user.sid,
        })
    }

    fn sid_to_string(sid: *mut c_void) -> io::Result<String> {
        let mut text = ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
            return Err(last_windows_error("Codex process SID conversion failed"));
        }
        if text.is_null() {
            return Err(io::Error::other("Codex process SID conversion is invalid"));
        }
        let result = unsafe {
            let mut length = 0usize;
            while length < SID_TEXT_LIMIT && *text.add(length) != 0 {
                length += 1;
            }
            if length == SID_TEXT_LIMIT {
                Err(io::Error::other("Codex process SID text is too long"))
            } else {
                String::from_utf16(std::slice::from_raw_parts(text, length))
                    .map_err(|_| io::Error::other("Codex process SID text is invalid"))
            }
        };
        unsafe {
            LocalFree(text.cast());
        }
        result
    }

    fn validate_environment_names(names: &[String]) -> io::Result<BTreeMap<String, String>> {
        if names.len() > MAX_ENVIRONMENT_VARIABLES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Codex daemon environment request is too large",
            ));
        }
        let mut wanted = BTreeMap::new();
        for name in names {
            if name.is_empty()
                || name.len() > MAX_ENVIRONMENT_NAME_LENGTH
                || name.contains(['=', '\0'])
                || name.chars().any(char::is_control)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Codex daemon environment variable name is invalid",
                ));
            }
            wanted
                .entry(name.to_lowercase())
                .or_insert_with(|| name.clone());
        }
        Ok(wanted)
    }

    fn verified_process_identity(
        process: *mut c_void,
        pid: u32,
        expected_birth: u64,
    ) -> io::Result<CodexSocketOwner> {
        ensure_process_running(process)?;
        let creation_token = process_creation_token(process)?;
        if creation_token != expected_birth {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon process generation changed",
            ));
        }
        let image = process_image_path(process)?;
        let image = final_path_by_name(&image)?;
        let user_identity = current_user_sid(process)?;
        ensure_process_running(process)?;
        if process_creation_token(process)? != creation_token {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon process generation changed",
            ));
        }
        Ok(CodexSocketOwner {
            pid,
            creation_token: creation_token.to_string(),
            image,
            user_identity,
        })
    }

    fn valid_user_address(address: usize) -> bool {
        (0x1_0000..=0x0000_7fff_ffff_ffff).contains(&(address as u64))
    }

    fn checked_user_address(base: usize, offset: usize) -> io::Result<usize> {
        let address = base
            .checked_add(offset)
            .filter(|address| valid_user_address(*address))
            .ok_or_else(|| io::Error::other("Codex daemon environment address is invalid"))?;
        Ok(address)
    }

    fn read_process_memory_exact(
        process: *mut c_void,
        address: usize,
        output: &mut [u8],
    ) -> io::Result<()> {
        if !valid_user_address(address) || output.is_empty() || output.len() > PAGE_SIZE {
            return Err(io::Error::other("Codex daemon memory address is invalid"));
        }
        let mut bytes_read = 0usize;
        if unsafe {
            ReadProcessMemory(
                process,
                address as *const c_void,
                output.as_mut_ptr().cast(),
                output.len(),
                &mut bytes_read,
            )
        } == 0
            || bytes_read != output.len()
        {
            return Err(last_windows_error(
                "Codex daemon launch environment could not be read",
            ));
        }
        Ok(())
    }

    fn read_process_pointer(process: *mut c_void, base: usize, offset: usize) -> io::Result<usize> {
        let address = checked_user_address(base, offset)?;
        let mut bytes = [0u8; std::mem::size_of::<usize>()];
        read_process_memory_exact(process, address, &mut bytes)?;
        let value = usize::from_le_bytes(bytes);
        if !valid_user_address(value) {
            return Err(io::Error::other(
                "Codex daemon environment pointer is invalid",
            ));
        }
        Ok(value)
    }

    fn decode_utf16(bytes: &[u8]) -> io::Result<String> {
        if !bytes.len().is_multiple_of(2) {
            return Err(io::Error::other(
                "Codex daemon environment block is invalid",
            ));
        }
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|word| u16::from_le_bytes(*word))
            .collect::<Vec<_>>();
        String::from_utf16(&units)
            .map_err(|_| io::Error::other("Codex daemon environment text is invalid"))
    }

    fn parse_environment_block(
        bytes: &[u8],
        wanted: &BTreeMap<String, String>,
    ) -> io::Result<BTreeMap<String, String>> {
        if bytes.len() < 4 || !bytes.len().is_multiple_of(2) || bytes.len() > MAX_ENVIRONMENT_BYTES
        {
            return Err(io::Error::other(
                "Codex daemon environment block has an invalid length",
            ));
        }
        let mut selected = BTreeMap::new();
        let mut entry_start = 0usize;
        while entry_start + 1 < bytes.len() {
            let mut entry_end = entry_start;
            while entry_end + 1 < bytes.len() && bytes[entry_end..entry_end + 2] != [0, 0] {
                entry_end += 2;
            }
            if entry_end == entry_start {
                break;
            }
            let delimiter = (entry_start..entry_end.saturating_sub(1))
                .step_by(2)
                .find(|index| bytes[*index..*index + 2] == [b'=', 0]);
            if let Some(delimiter) = delimiter
                && delimiter > entry_start
            {
                let name = decode_utf16(&bytes[entry_start..delimiter])?;
                if let Some(requested_name) = wanted.get(&name.to_lowercase()) {
                    let value_start = delimiter + 2;
                    let value = decode_utf16(&bytes[value_start..entry_end])?;
                    if value.len() > MAX_ENVIRONMENT_NAME_LENGTH * 32 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Codex daemon environment value exceeds its limit",
                        ));
                    }
                    selected.insert(requested_name.clone(), value);
                }
            }
            entry_start = entry_end + 2;
        }
        Ok(selected)
    }

    fn read_environment_block(
        process: *mut c_void,
        wanted: &BTreeMap<String, String>,
    ) -> io::Result<BTreeMap<String, String>> {
        let mut information = std::mem::MaybeUninit::<ProcessBasicInformation>::zeroed();
        let mut returned_length = 0u32;
        let information = unsafe {
            let pointer = information.as_mut_ptr();
            let status = NtQueryInformationProcess(
                process,
                0,
                pointer.cast(),
                std::mem::size_of::<ProcessBasicInformation>() as Dword,
                &mut returned_length,
            );
            if status < 0
                || returned_length < std::mem::size_of::<ProcessBasicInformation>() as Dword
            {
                return Err(io::Error::other(
                    "Codex daemon process environment metadata is unavailable",
                ));
            }
            information.assume_init()
        };
        let peb = information.peb_base_address as usize;
        if !valid_user_address(peb) {
            return Err(io::Error::other("Codex daemon PEB address is invalid"));
        }
        let parameters = read_process_pointer(process, peb, 0x20)?;
        let environment = read_process_pointer(process, parameters, 0x80)?;
        if environment % 2 != 0 {
            return Err(io::Error::other(
                "Codex daemon environment pointer is misaligned",
            ));
        }

        let mut bytes = Vec::new();
        let result = (|| {
            let mut offset = 0usize;
            while offset < MAX_ENVIRONMENT_BYTES {
                let address = checked_user_address(environment, offset)?;
                let page_remaining = PAGE_SIZE - (address % PAGE_SIZE);
                let length = page_remaining.min(MAX_ENVIRONMENT_BYTES - offset);
                let previous_length = bytes.len();
                let new_length = previous_length + length;
                bytes.resize(new_length, 0);
                read_process_memory_exact(
                    process,
                    address,
                    &mut bytes[previous_length..new_length],
                )?;
                let scan_start = previous_length.saturating_sub(2) & !1;
                let end = (scan_start..bytes.len().saturating_sub(3))
                    .step_by(2)
                    .find(|index| bytes[*index..*index + 4] == [0, 0, 0, 0]);
                if let Some(end) = end {
                    bytes.truncate(end + 4);
                    return parse_environment_block(&bytes, wanted);
                }
                offset += length;
            }
            Err(io::Error::other(
                "Codex daemon environment block exceeds its limit",
            ))
        })();
        bytes.fill(0);
        result
    }

    pub(super) fn read_verified_codex_environment(
        owner: &CodexSocketOwner,
        names: &[String],
    ) -> io::Result<BTreeMap<String, String>> {
        let wanted = validate_environment_names(names)?;
        if wanted.is_empty() {
            return Ok(BTreeMap::new());
        }
        let expected_birth = checked_expected_generation(&CodexDaemonGeneration {
            pid: owner.pid,
            creation_token: owner.creation_token.clone(),
        })?;
        let process = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ | SYNCHRONIZE,
                0,
                owner.pid,
            )
        };
        if process.is_null() {
            return Err(last_windows_error(
                "Codex daemon process environment could not be opened",
            ));
        }
        let process = HandleGuard(process);
        let before = verified_process_identity(process.0, owner.pid, expected_birth)?;
        if before != *owner {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon identity changed before environment inspection",
            ));
        }
        let values = read_environment_block(process.0, &wanted)?;
        let after = verified_process_identity(process.0, owner.pid, expected_birth)?;
        if after != before {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon identity changed during environment inspection",
            ));
        }
        Ok(values)
    }

    mod drain;
    mod maintenance;
    pub use drain::CodexControl;
    pub use maintenance::CodexMaintenance;

    struct VerifiedPeer {
        owner: CodexSocketOwner,
        process: HandleGuard,
        socket: SocketGuard,
        _winsock: WsaGuard,
    }

    fn open_verified_peer(
        socket_path: &Path,
        selected_executable: &Path,
        expected_generation: &CodexDaemonGeneration,
    ) -> io::Result<VerifiedPeer> {
        let expected_birth = checked_expected_generation(expected_generation)?;
        let parent_before = validate_socket_parent(socket_path)?;
        let selected_executable = selected_executable.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Selected Codex executable path is not valid UTF-8",
            )
        })?;
        let selected_image = final_path_by_name(selected_executable)?;
        let (_winsock, socket) = connect_existing(socket_path)?;
        if validate_socket_parent(socket_path)? != parent_before {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket parent changed during owner inspection",
            ));
        }
        let peer_pid = peer_pid(socket.0)?;
        if peer_pid != expected_generation.pid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex socket peer PID does not match the expected daemon generation",
            ));
        }
        let process =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, peer_pid) };
        if process.is_null() {
            return Err(last_windows_error(
                "Codex daemon process could not be opened",
            ));
        }
        let process = HandleGuard(process);
        let owner = verified_process_identity(process.0, peer_pid, expected_birth)?;
        if !paths_equal(&owner.image, &selected_image)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Codex daemon image does not match the selected executable",
            ));
        }
        Ok(VerifiedPeer {
            owner,
            process,
            socket,
            _winsock,
        })
    }

    pub(super) fn inspect_codex_socket_owner(
        socket_path: &Path,
        selected_executable: &Path,
        expected_generation: &CodexDaemonGeneration,
    ) -> io::Result<CodexSocketOwner> {
        Ok(open_verified_peer(socket_path, selected_executable, expected_generation)?.owner)
    }

    #[cfg(test)]
    mod directory_path_tests {
        use super::{super::normalize_windows_path, normalize_windows_directory_path};

        #[test]
        fn accepts_local_drive_roots_without_relaxing_socket_paths() {
            assert_eq!(
                normalize_windows_directory_path(r"C:\"),
                Some(r"C:\".into())
            );
            assert_eq!(
                normalize_windows_directory_path(r"\\?\C:\"),
                Some(r"C:\".into())
            );
            assert_eq!(normalize_windows_directory_path(r"\\server\share"), None);
            assert_eq!(
                normalize_windows_directory_path(r"\\?\UNC\server\share"),
                None
            );
            assert_eq!(normalize_windows_path(r"C:\"), None);
        }
    }

    #[cfg(test)]
    mod socket_owner_tests {
        use super::{
            AF_UNIX, GetCurrentProcess, SockAddrUn, SocketGuard, WsaGuard,
            inspect_codex_socket_owner, process_creation_token, socket, socket_address_bytes,
        };
        use crate::codex_runtime::CodexDaemonGeneration;
        use std::ffi::c_void;
        use std::io;
        use std::path::{Path, PathBuf};

        #[link(name = "ws2_32")]
        unsafe extern "system" {
            fn bind(socket: usize, address: *const c_void, address_len: i32) -> i32;
            fn listen(socket: usize, backlog: i32) -> i32;
        }

        struct Listener {
            _winsock: WsaGuard,
            _socket: SocketGuard,
            path: PathBuf,
        }

        impl Drop for Listener {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.path);
            }
        }

        fn listener(path: &Path) -> io::Result<Listener> {
            let winsock = WsaGuard::start()?;
            let socket = unsafe { socket(AF_UNIX, super::SOCK_STREAM, 0) };
            if socket == super::INVALID_SOCKET {
                return Err(super::last_winsock_error(
                    "test AF_UNIX socket creation failed",
                ));
            }
            let socket = SocketGuard(socket);
            let address = SockAddrUn {
                family: AF_UNIX as u16,
                path: socket_address_bytes(path.to_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "test socket path is not UTF-8")
                })?)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "test socket path is invalid")
                })?,
            };
            let address_length = std::mem::size_of::<SockAddrUn>() as i32;
            if unsafe {
                bind(
                    socket.0,
                    (&address as *const SockAddrUn).cast(),
                    address_length,
                )
            } != 0
            {
                return Err(super::last_winsock_error("test AF_UNIX bind failed"));
            }
            if unsafe { listen(socket.0, 1) } != 0 {
                return Err(super::last_winsock_error("test AF_UNIX listen failed"));
            }
            Ok(Listener {
                _winsock: winsock,
                _socket: socket,
                path: path.to_path_buf(),
            })
        }

        fn current_generation() -> CodexDaemonGeneration {
            let pid = std::process::id();
            let token = process_creation_token(unsafe { GetCurrentProcess() }).unwrap();
            CodexDaemonGeneration {
                pid,
                creation_token: token.to_string(),
            }
        }

        fn test_directory() -> tempfile::TempDir {
            tempfile::Builder::new()
                .prefix("bridge-platform-af-unix-")
                .tempdir_in(Path::new(r"C:\"))
                .unwrap()
        }

        #[test]
        fn connects_existing_af_unix_endpoint_and_verifies_peer_pid() {
            let directory = test_directory();
            let socket_path = directory.path().join("app-server-control.sock");
            let _listener = listener(&socket_path).unwrap();
            let executable = std::env::current_exe().unwrap();
            let owner =
                inspect_codex_socket_owner(&socket_path, &executable, &current_generation())
                    .unwrap();

            assert_eq!(owner.pid, std::process::id());
            assert!(!owner.creation_token.is_empty());
            assert!(!owner.image.is_empty());
            assert!(owner.user_identity.starts_with("sid:S-"));
        }

        #[test]
        fn classifies_missing_af_unix_listener_as_connection_refused_without_owner() {
            let directory = test_directory();
            let socket_path = directory.path().join("missing-control.sock");
            let executable = std::env::current_exe().unwrap();
            let error =
                inspect_codex_socket_owner(&socket_path, &executable, &current_generation())
                    .unwrap_err();
            let text = error.to_string();

            assert_eq!(error.kind(), io::ErrorKind::Other);
            assert!(text.contains("10061"), "unexpected error: {text}");
            assert!(
                text.contains("connection failed"),
                "unexpected error: {text}"
            );
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use windows_x64::{CodexControl, CodexMaintenance};

#[cfg(all(windows, target_arch = "x86_64"))]
pub fn inspect_codex_socket_owner(
    socket_path: &Path,
    selected_executable: &Path,
    expected_generation: &CodexDaemonGeneration,
) -> io::Result<CodexSocketOwner> {
    windows_x64::inspect_codex_socket_owner(socket_path, selected_executable, expected_generation)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub fn read_verified_codex_environment(
    owner: &CodexSocketOwner,
    names: &[String],
) -> io::Result<std::collections::BTreeMap<String, String>> {
    windows_x64::read_verified_codex_environment(owner, names)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub fn inspect_codex_socket_owner(
    _socket_path: &Path,
    _selected_executable: &Path,
    _expected_generation: &CodexDaemonGeneration,
) -> io::Result<CodexSocketOwner> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Codex socket owner inspection requires Windows x64",
    ))
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub fn read_verified_codex_environment(
    _owner: &CodexSocketOwner,
    _names: &[String],
) -> io::Result<std::collections::BTreeMap<String, String>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Codex daemon environment inspection requires Windows x64",
    ))
}

#[cfg(test)]
mod tests {
    #[cfg(any(unix, all(windows, target_arch = "x86_64")))]
    use super::inspect_local_directory;
    use super::{normalize_windows_path, socket_address_bytes};
    #[cfg(any(unix, all(windows, target_arch = "x86_64")))]
    use std::path::Path;

    #[test]
    fn normalizes_extended_drive_and_unc_prefixes() {
        assert_eq!(
            normalize_windows_path(r"\\?\C:\Users\Codex\codex.exe"),
            Some(r"C:\Users\Codex\codex.exe".into())
        );
        assert_eq!(
            normalize_windows_path(r"\\?\UNC\server\share\codex.exe"),
            Some(r"\\server\share\codex.exe".into())
        );
        assert_eq!(
            normalize_windows_path(r"C:/Users/Codex/codex.exe"),
            Some(r"C:\Users\Codex\codex.exe".into())
        );
    }

    #[test]
    fn rejects_noncanonical_or_device_paths() {
        for path in [
            "",
            "codex.exe",
            r"C:\Users\..\codex.exe",
            r"C:\Users\Codex\",
            r"\\.\pipe\codex",
            r"\??\C:\codex.exe",
            "C:\\codex\0.exe",
        ] {
            assert_eq!(normalize_windows_path(path), None, "{path:?}");
        }
    }

    #[test]
    fn validates_af_unix_path_byte_limit() {
        let valid = format!(r"C:\{}", "a".repeat(100));
        assert!(socket_address_bytes(&valid).is_some());
        let too_long = format!(r"C:\{}", "a".repeat(106));
        assert!(socket_address_bytes(&too_long).is_none());
        assert!(socket_address_bytes(r"C:\a\..\socket").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn inspects_local_directory_identity_and_rejects_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let directory = root.join("workspace");
        std::fs::create_dir(&directory).unwrap();
        let first = inspect_local_directory(&directory).unwrap();
        let second = inspect_local_directory(&directory).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.canonical_path, directory.to_str().unwrap());
        assert!(first.object_id.starts_with("unix:"));

        let link = root.join("link");
        std::os::unix::fs::symlink(&directory, &link).unwrap();
        assert!(inspect_local_directory(Path::new(&link)).is_err());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn inspects_windows_local_directory_identity_and_rejects_files() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("workspace");
        std::fs::create_dir(&directory).unwrap();

        let first = inspect_local_directory(&directory).unwrap();
        let second = inspect_local_directory(&directory).unwrap();
        assert_eq!(first, second);
        assert!(!first.canonical_path.is_empty());
        assert!(first.object_id.starts_with("windows:"));

        let file = temp.path().join("regular-file");
        std::fs::write(&file, "not a directory").unwrap();
        let error = inspect_local_directory(Path::new(&file)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn rejects_windows_directory_junctions() {
        use std::process::Command;

        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("workspace");
        let junction = temp.path().join("workspace-junction");
        std::fs::create_dir(&target).unwrap();

        let output = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/j"])
            .arg(&junction)
            .arg(&target)
            .output()
            .expect("cmd.exe must be available on Windows");
        assert!(
            output.status.success(),
            "failed to create directory junction: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let error = inspect_local_directory(Path::new(&junction)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_codex_owner_tests {
    use super::inspect_linux_codex_socket_owner;
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    use std::path::Path;

    fn bind_private_socket(directory: &Path, name: &str) -> (std::path::PathBuf, UnixListener) {
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = directory.join(name);
        let listener = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        (socket, listener)
    }

    #[test]
    fn proves_the_local_peer_pid_uid_executable_and_start_time() {
        let directory = tempfile::tempdir().unwrap();
        let (socket, _listener) = bind_private_socket(directory.path(), "app-server-control.sock");
        let executable = std::env::current_exe().unwrap().canonicalize().unwrap();

        let owner = inspect_linux_codex_socket_owner(&socket, &executable).unwrap();

        assert_eq!(owner.pid, std::process::id());
        assert!(!owner.creation_token.is_empty());
        assert!(
            owner
                .creation_token
                .bytes()
                .all(|byte| byte.is_ascii_digit())
        );
        assert_eq!(owner.image, executable.to_string_lossy());
        assert_eq!(
            owner.user_identity,
            format!("uid:{}", unsafe { libc::geteuid() })
        );
    }

    #[test]
    fn rejects_a_peer_running_another_executable() {
        let directory = tempfile::tempdir().unwrap();
        let (socket, _listener) = bind_private_socket(directory.path(), "app-server-control.sock");
        let executable = directory.path().join("other-codex");
        std::fs::write(&executable, b"not the listening process").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();

        let error = inspect_linux_codex_socket_owner(&socket, &executable).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn accepts_a_private_codex_control_link_and_rejects_unsafe_targets() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let control = directory.path().join("control");
        let runtime = directory.path().join("runtime");
        std::fs::create_dir(&control).unwrap();
        std::fs::create_dir(&runtime).unwrap();
        let (socket, _listener) = bind_private_socket(&runtime, "app-server-control.sock");
        std::fs::set_permissions(&control, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = control.join("app-server-control.sock");
        symlink(&socket, &link).unwrap();
        let executable = std::env::current_exe().unwrap();

        let owner = inspect_linux_codex_socket_owner(&link, &executable).unwrap();
        assert_eq!(owner.pid, std::process::id());

        let invalid_name = control.join("socket-alias");
        symlink(&socket, &invalid_name).unwrap();
        assert!(inspect_linux_codex_socket_owner(&invalid_name, &executable).is_err());

        let dangling_control = directory.path().join("dangling-control");
        std::fs::create_dir(&dangling_control).unwrap();
        std::fs::set_permissions(&dangling_control, std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let dangling = dangling_control.join("app-server-control.sock");
        symlink(runtime.join("missing.sock"), &dangling).unwrap();
        assert!(inspect_linux_codex_socket_owner(&dangling, &executable).is_err());

        let regular_file = runtime.join("not-a-socket");
        std::fs::write(&regular_file, b"not a socket").unwrap();
        let non_socket_control = directory.path().join("non-socket-control");
        std::fs::create_dir(&non_socket_control).unwrap();
        std::fs::set_permissions(&non_socket_control, std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let non_socket_link = non_socket_control.join("app-server-control.sock");
        symlink(&regular_file, &non_socket_link).unwrap();
        assert!(inspect_linux_codex_socket_owner(&non_socket_link, &executable).is_err());

        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o770)).unwrap();
        assert!(inspect_linux_codex_socket_owner(&link, &executable).is_err());

        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o660)).unwrap();
        assert!(inspect_linux_codex_socket_owner(&link, &executable).is_err());

        std::fs::set_permissions(&control, std::fs::Permissions::from_mode(0o770)).unwrap();
        assert_eq!(
            inspect_linux_codex_socket_owner(&link, &executable)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
}
