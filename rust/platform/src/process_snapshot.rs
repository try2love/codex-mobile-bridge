use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProcessSnapshot {
    pub pid: u32,
    pub creation_time_100ns: u64,
    pub image_path: PathBuf,
    pub user_sid: String,
}

#[cfg(windows)]
pub fn snapshot_processes_for_executable(
    executable_path: &Path,
) -> io::Result<Vec<ProcessSnapshot>> {
    Ok(windows::processes_with_parents(executable_path)?
        .into_iter()
        .map(|(process, _)| process)
        .collect())
}

#[cfg(windows)]
pub(crate) use windows::{
    processes_with_parents, verified_command, verified_launch, verified_parents,
};

#[cfg(windows)]
pub use windows::{codex_processes_stopped, other_codex_processes_stopped};

#[cfg(windows)]
pub(crate) fn process_snapshot_for_pid(pid: u32) -> io::Result<Option<ProcessSnapshot>> {
    windows::process_snapshot_for_pid(pid)
}

#[cfg(not(windows))]
pub fn snapshot_processes_for_executable(
    executable_path: &Path,
) -> io::Result<Vec<ProcessSnapshot>> {
    let _ = executable_path;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "read-only executable process snapshots are unavailable on this platform",
    ))
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::{OsStr, OsString, c_void};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::MetadataExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, GetLastError,
        INVALID_HANDLE_VALUE, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    use windows_sys::Win32::Security::{
        GetLengthSid, GetTokenInformation, IsValidSid, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FindClose, FindFirstFileW, WIN32_FIND_DATAW,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
    };

    const IMAGE_PATH_CAPACITY: usize = 32_768;
    const TOKEN_BUFFER_LIMIT: usize = 4096;
    const MAX_SID_LENGTH: usize = 68;

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub(crate) fn processes_with_parents(
        executable_path: &Path,
    ) -> io::Result<Vec<(ProcessSnapshot, u32)>> {
        let canonical_executable = validate_executable_path(executable_path)?;
        let executable_name = canonical_executable
            .file_name()
            .ok_or_else(|| invalid_path("executable file name is missing"))?;
        let short_name = alternate_name(&canonical_executable, executable_name)?;
        let mut matches = Vec::new();
        visit_processes(|entry| {
            if matches_executable_name(&entry.szExeFile, executable_name, short_name.as_deref())
                && let Some(process) =
                    inspect_process(entry.th32ProcessID, Some(&canonical_executable))?
            {
                matches.push((process, entry.th32ParentProcessID));
            }
            Ok(())
        })?;
        matches.sort_by_key(|(process, _)| process.pid);
        Ok(matches)
    }

    /// Look up an already identified chain in one fresh Toolhelp snapshot.
    /// An absence check must instead enumerate all candidates for the image.
    pub(crate) fn verified_parents(processes: &[&ProcessSnapshot]) -> io::Result<Vec<u32>> {
        let changed = || io::Error::new(io::ErrorKind::PermissionDenied, "process chain changed");
        let check_live = || -> io::Result<()> {
            for expected in processes {
                if process_snapshot_for_pid(expected.pid)?.as_ref() != Some(*expected) {
                    return Err(changed());
                }
            }
            Ok(())
        };
        check_live()?;
        let mut parents = vec![None; processes.len()];
        visit_processes(|entry| {
            let Some(index) = processes.iter().position(|p| p.pid == entry.th32ProcessID) else {
                return Ok(());
            };
            let image = validate_executable_path(&processes[index].image_path.canonicalize()?)?;
            let name = image.file_name().ok_or_else(changed)?;
            let short_name = alternate_name(&image, name)?;
            if !matches_executable_name(&entry.szExeFile, name, short_name.as_deref())
                || parents[index].replace(entry.th32ParentProcessID).is_some()
            {
                return Err(changed());
            }
            Ok(())
        })?;
        check_live()?;
        parents
            .into_iter()
            .map(|id| id.ok_or_else(changed))
            .collect()
    }

    /// A matching name can veto an offline edit even when the process cannot be
    /// opened. This check never authorizes signalling or terminating a process.
    pub fn codex_processes_stopped() -> io::Result<bool> {
        other_codex_processes_stopped(&[])
    }

    /// The caller must separately verify the daemon and its own open proxy.
    pub fn other_codex_processes_stopped(verified: &[u32]) -> io::Result<bool> {
        let mut stopped = true;
        visit_processes(|entry| {
            if [
                "Codex.exe",
                "ChatGPT.exe",
                "codex-x86_64-pc-windows-msvc.exe",
                "codex-aarch64-pc-windows-msvc.exe",
            ]
            .iter()
            .any(|name| compare_names(&entry.szExeFile, OsStr::new(name)))
                && !verified.contains(&entry.th32ProcessID)
            {
                stopped = false;
            }
            Ok(())
        })?;
        Ok(stopped)
    }

    fn visit_processes(
        mut visit: impl FnMut(&PROCESSENTRY32W) -> io::Result<()>,
    ) -> io::Result<()> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return Err(last_error("process enumeration snapshot is unavailable"));
        }
        let snapshot = Handle(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Process32FirstW(snapshot.0, &mut entry) } == 0 {
            let error = unsafe { GetLastError() };
            if error == ERROR_NO_MORE_FILES {
                return Ok(());
            }
            return Err(io::Error::from_raw_os_error(error as i32));
        }

        loop {
            if entry.th32ProcessID != 0 {
                visit(&entry)?;
            }
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            unsafe {
                SetLastError(0);
            }
            if unsafe { Process32NextW(snapshot.0, &mut entry) } == 0 {
                let error = unsafe { GetLastError() };
                if error == ERROR_NO_MORE_FILES {
                    break;
                }
                return Err(io::Error::from_raw_os_error(error as i32));
            }
        }
        Ok(())
    }

    pub(super) fn process_snapshot_for_pid(pid: u32) -> io::Result<Option<ProcessSnapshot>> {
        inspect_process(pid, None)
    }

    // Only the image basename is needed. Resolving a whole short path requires
    // listing protected ancestors (e.g. WindowsApps) even for a readable file.
    pub(super) fn alternate_name(path: &Path, name: &OsStr) -> io::Result<Option<OsString>> {
        let source = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: path is canonical and NUL terminated, data is writable.
        let search = unsafe { FindFirstFileW(source.as_ptr(), &mut data) };
        if search == INVALID_HANDLE_VALUE {
            return Err(last_error("image file names are unavailable"));
        }
        // SAFETY: the search handle was just returned by FindFirstFileW.
        if unsafe { FindClose(search) } == 0 {
            return Err(last_error("cannot close image name search"));
        }
        if !compare_names(&data.cFileName, name)
            || data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(invalid_path("image changed during name lookup"));
        }
        let end = data
            .cAlternateFileName
            .iter()
            .position(|&c| c == 0)
            .ok_or_else(|| invalid_path("invalid alternate image name"))?;
        Ok((end > 0).then(|| OsString::from_wide(&data.cAlternateFileName[..end])))
    }

    fn validate_executable_path(path: &Path) -> io::Result<PathBuf> {
        if !path.is_absolute() {
            return Err(invalid_path("executable path must be absolute"));
        }
        let has_file_system_prefix = matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(prefix))
                if matches!(
                    prefix.kind(),
                    std::path::Prefix::Disk(_)
                        | std::path::Prefix::VerbatimDisk(_)
                        | std::path::Prefix::UNC(_, _)
                        | std::path::Prefix::VerbatimUNC(_, _)
                )
        );
        if !has_file_system_prefix {
            return Err(invalid_path(
                "executable path must be an ordinary file-system path",
            ));
        }
        let canonical = path.canonicalize()?;
        if !same_path(path, &canonical) {
            return Err(invalid_path("executable path must be canonical"));
        }
        let mut current = PathBuf::new();
        for component in path.components() {
            current.push(component.as_os_str());
            if !matches!(component, std::path::Component::Normal(_)) {
                continue;
            }
            let metadata = std::fs::symlink_metadata(&current)?;
            if metadata.file_type().is_symlink()
                || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return Err(invalid_path(
                    "executable path must not traverse a reparse point",
                ));
            }
        }
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(invalid_path("executable path must name a regular file"));
        }
        Ok(canonical)
    }

    fn inspect_process(
        pid: u32,
        expected_image: Option<&Path>,
    ) -> io::Result<Option<ProcessSnapshot>> {
        let Some(process) = open_process(pid)? else {
            return Ok(None);
        };
        while_running(process.0, || {
            inspect_running_process(process.0, pid, expected_image)
        })
        .map(Option::flatten)
    }

    // Query APIs can fail while an already-open process is exiting. Only the
    // same signalled kernel handle settles that race; an unreadable live process
    // or a failed wait remains unknown and must veto a destructive operation.
    fn while_running<T>(
        process: *mut c_void,
        inspect: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        if !is_running(process, 0)? {
            return Ok(None);
        }
        let observed = inspect();
        // Image queries can lose access just before Windows signals termination.
        // Wait only on this handle, never repeat the operation or reopen the PID.
        let settle_ms = if observed.is_err() { 50 } else { 0 };
        if is_running(process, settle_ms)? {
            observed.map(Some)
        } else {
            Ok(None)
        }
    }

    fn inspect_running_process(
        process: *mut c_void,
        pid: u32,
        expected_image: Option<&Path>,
    ) -> io::Result<Option<ProcessSnapshot>> {
        let creation_before = creation_time(process)?;
        let image_before = process_image(process)?;
        // QueryFullProcessImageNameW may preserve a short directory or file
        // name even when the installed image was discovered by its long path.
        if let Some(expected) = expected_image
            && !same_path(&image_before, expected)
            && !same_path(&image_before.canonicalize()?, expected)
        {
            return Ok(None);
        }
        let user_before = process_user_sid(process)?;
        let creation_after = creation_time(process)?;
        let image_after = process_image(process)?;
        let user_after = process_user_sid(process)?;
        if creation_before != creation_after
            || !same_path(&image_before, &image_after)
            || user_before != user_after
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "process identity changed during inspection",
            ));
        }
        Ok(Some(ProcessSnapshot {
            pid,
            creation_time_100ns: creation_after,
            image_path: image_after,
            user_sid: user_after,
        }))
    }

    fn open_process(pid: u32) -> io::Result<Option<Handle>> {
        let process = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if process.is_null() {
            let error = unsafe { GetLastError() };
            if error == ERROR_INVALID_PARAMETER {
                return Ok(None);
            }
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        Ok(Some(Handle(process)))
    }

    // Read only the launch command of an already matched, same-user process.
    // Keep the digest for comparison. Never expose the command to the desktop.
    pub(crate) fn verified_command(expected: &ProcessSnapshot) -> io::Result<String> {
        use windows_sys::Wdk::System::Threading::{
            NtQueryInformationProcess, ProcessCommandLineInformation,
        };
        use windows_sys::Win32::Foundation::UNICODE_STRING;
        use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;

        let changed = || io::Error::other("application process identity is unavailable");
        let session = |pid| {
            let mut id = 0;
            if unsafe { ProcessIdToSessionId(pid, &mut id) } == 0 {
                return Err(changed());
            }
            Ok(id)
        };
        let process = open_process(expected.pid)?.ok_or_else(changed)?;
        if creation_time(process.0)? != expected.creation_time_100ns
            || process_user_sid(process.0)? != expected.user_sid
            || process_user_sid(unsafe {
                windows_sys::Win32::System::Threading::GetCurrentProcess()
            })? != expected.user_sid
            || session(expected.pid)? != session(std::process::id())?
        {
            return Err(changed());
        }

        // The kernel returns a UNICODE_STRING and its inline UTF-16 payload.
        // Address the bytes via the original buffer after checking both bounds.
        let mut buffer = vec![0usize; 65536 / size_of::<usize>() + 2];
        let capacity = size_of_val(buffer.as_slice());
        let mut used = 0;
        let status = unsafe {
            NtQueryInformationProcess(
                process.0,
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                capacity as u32,
                &mut used,
            )
        };
        if status != 0 || !(size_of::<UNICODE_STRING>()..=capacity).contains(&(used as usize)) {
            return Err(changed());
        }
        let value = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
        let offset = (value.Buffer as usize)
            .checked_sub(buffer.as_ptr() as usize)
            .ok_or_else(changed)?;
        let length = value.Length as usize;
        if offset < size_of::<UNICODE_STRING>()
            || !offset.is_multiple_of(2)
            || length == 0
            || !length.is_multiple_of(2)
            || length > value.MaximumLength as usize
            || offset
                .checked_add(length)
                .is_none_or(|end| end > used as usize)
        {
            return Err(changed());
        }
        let command = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().byte_add(offset).cast::<u16>(), length / 2)
        };
        let raw = String::from_utf16(command).map_err(|_| changed())?;
        if raw.contains('\0') || process_snapshot_for_pid(expected.pid)?.as_ref() != Some(expected)
        {
            return Err(changed());
        }
        Ok(raw)
    }

    pub(crate) fn verified_launch(expected: &ProcessSnapshot) -> io::Result<([u8; 32], bool)> {
        use sha2::{Digest, Sha256};

        let raw = verified_command(expected)?;
        let flags = raw.replace('"', "").to_ascii_lowercase();
        let child = flags
            .split_ascii_whitespace()
            .any(|word| word.starts_with("--type="));
        if !child && (flags.contains("--user-data-dir") || flags.contains("--profile")) {
            return Err(io::Error::other("application uses a separate profile"));
        }
        Ok((Sha256::digest(raw.as_bytes()).into(), child))
    }

    fn is_running(process: *mut c_void, timeout_ms: u32) -> io::Result<bool> {
        match unsafe { WaitForSingleObject(process, timeout_ms) } {
            WAIT_OBJECT_0 => Ok(false),
            WAIT_TIMEOUT => Ok(true),
            _ => Err(last_error("process liveness is unknown")),
        }
    }

    fn creation_time(process: *mut c_void) -> io::Result<u64> {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) }
            == 0
        {
            return Err(last_error("process creation time is unavailable"));
        }
        let creation_time =
            (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        if creation_time == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process creation time is invalid",
            ));
        }
        Ok(creation_time)
    }

    fn process_image(process: *mut c_void) -> io::Result<PathBuf> {
        let mut buffer = vec![0u16; IMAGE_PATH_CAPACITY];
        let mut length = buffer.len() as u32;
        if unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) } == 0
        {
            return Err(last_error("process image path is unavailable"));
        }
        if length == 0 || length as usize > buffer.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process image path length is invalid",
            ));
        }
        let image = PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
        Ok(image)
    }

    fn process_user_sid(process: *mut c_void) -> io::Result<String> {
        let mut token = ptr::null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(last_error("process user identity is unavailable"));
        }
        if token.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process token handle is invalid",
            ));
        }
        let token = Handle(token);
        let mut required = 0u32;
        unsafe {
            GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &mut required);
        }
        if required == 0 || required as usize > TOKEN_BUFFER_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process user identity size is invalid",
            ));
        }
        let word_count = (required as usize).div_ceil(std::mem::size_of::<u64>());
        let mut storage = vec![0u64; word_count];
        let mut returned = 0u32;
        if unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                storage.as_mut_ptr().cast(),
                required,
                &mut returned,
            )
        } == 0
        {
            return Err(last_error("process user identity is unavailable"));
        }
        if returned < std::mem::size_of::<TOKEN_USER>() as u32 || returned > required {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process user identity response is incomplete",
            ));
        }
        let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
        let sid = user.User.Sid;
        let buffer_start = storage.as_ptr() as usize;
        let buffer_end = buffer_start + returned as usize;
        let sid_start = sid as usize;
        if sid.is_null()
            || sid_start < buffer_start
            || sid_start
                .checked_add(8)
                .is_none_or(|minimum_end| minimum_end > buffer_end)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process user SID is invalid",
            ));
        }
        let sid_length = unsafe { GetLengthSid(sid) } as usize;
        if !(8..=MAX_SID_LENGTH).contains(&sid_length)
            || sid_start < buffer_start
            || sid_start
                .checked_add(sid_length)
                .is_none_or(|end| end > buffer_end)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process user SID is outside its token response",
            ));
        }
        let bytes = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), sid_length) };
        let subauthority_count = usize::from(bytes[1]);
        if bytes[0] != 1
            || subauthority_count > 15
            || sid_length != 8 + subauthority_count * 4
            || sid_start
                .checked_add(sid_length)
                .is_none_or(|end| end > buffer_end)
            || unsafe { IsValidSid(sid) } == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process user SID structure is invalid",
            ));
        }
        let authority = bytes[2..8]
            .iter()
            .fold(0u64, |value, byte| (value << 8) | u64::from(*byte));
        let mut identity = format!("S-{}-{authority}", bytes[0]);
        for subauthority in bytes[8..].as_chunks::<4>().0 {
            identity.push('-');
            identity.push_str(&u32::from_le_bytes(*subauthority).to_string());
        }
        Ok(identity)
    }

    fn compare_names(process_name: &[u16], executable_name: &OsStr) -> bool {
        let process_end = process_name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(process_name.len());
        let process_name = OsString::from_wide(&process_name[..process_end]);
        compare_ordinal_ignore_case(&process_name, executable_name)
    }

    pub(super) fn matches_executable_name(
        process_name: &[u16],
        executable_name: &OsStr,
        short_name: Option<&OsStr>,
    ) -> bool {
        compare_names(process_name, executable_name)
            || short_name.is_some_and(|name| compare_names(process_name, name))
    }

    pub(super) fn same_path(left: &Path, right: &Path) -> bool {
        let left = normalized_path(left);
        let right = normalized_path(right);
        compare_ordinal_ignore_case(OsStr::new(&left), OsStr::new(&right))
    }

    fn normalized_path(path: &Path) -> String {
        let mut value = path.to_string_lossy().replace('/', "\\");
        if value
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("\\\\?\\UNC\\"))
        {
            value = format!("\\\\{}", &value[8..]);
        } else if value.starts_with("\\\\?\\") {
            value.drain(..4);
        }
        value
    }

    fn compare_ordinal_ignore_case(left: &OsStr, right: &OsStr) -> bool {
        let left = left.encode_wide().collect::<Vec<_>>();
        let right = right.encode_wide().collect::<Vec<_>>();
        if left.len() > i32::MAX as usize || right.len() > i32::MAX as usize {
            return false;
        }
        unsafe {
            CompareStringOrdinal(
                left.as_ptr(),
                left.len() as i32,
                right.as_ptr(),
                right.len() as i32,
                1,
            ) == CSTR_EQUAL
        }
    }

    fn invalid_path(message: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }

    fn last_error(message: &str) -> io::Error {
        let error = unsafe { GetLastError() };
        if error == 0 {
            io::Error::other(message)
        } else {
            io::Error::other(format!("{message} (Windows error {error})"))
        }
    }

    #[cfg(test)]
    mod observation_tests {
        use super::*;
        use std::process::{Command, Stdio};

        #[test]
        fn unreadable_live_process_still_fails_closed() {
            let process = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() };
            let error = while_running(process, || Err::<(), _>(io::Error::from_raw_os_error(5)))
                .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(5));
        }

        #[test]
        fn query_failure_is_settled_only_by_the_same_process_handle_exiting() {
            let executable =
                PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/sort.exe");
            let mut child = Command::new(executable)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let process = open_process(child.id()).unwrap().unwrap();
            let observed = while_running(process.0, || {
                drop(child.stdin.take());
                assert!(child.wait().unwrap().success());
                Err::<(), _>(io::Error::from_raw_os_error(5))
            })
            .unwrap();
            assert!(observed.is_none());
            assert!(
                while_running::<()>(process.0, || {
                    panic!("an exited process must not be queried again")
                })
                .unwrap()
                .is_none()
            );
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{snapshot_processes_for_executable, windows};
    use std::path::Path;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::{ffi::OsStr, io::Read, os::windows::ffi::OsStrExt};

    const HELPER_MARKER: &str = "BRIDGE_PLATFORM_PROCESS_SNAPSHOT_HELPER";

    struct HelperProcess {
        child: Child,
        input: Option<ChildStdin>,
    }

    impl Drop for HelperProcess {
        fn drop(&mut self) {
            self.input.take();
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }

    #[test]
    fn helper_child() {
        if std::env::var_os(HELPER_MARKER).is_some() {
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input).unwrap();
        }
    }

    #[test]
    fn matches_long_executable_name_when_short_name_is_unavailable() {
        let process_name = OsStr::new("CLAUDE.EXE")
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        assert!(windows::matches_executable_name(
            &process_name,
            OsStr::new("Claude.exe"),
            None
        ));
    }

    #[test]
    fn snapshots_only_exact_synthetic_helper_image() {
        let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
        let mut child = Command::new(&executable)
            .arg("--exact")
            .arg("process_snapshot::tests::helper_child")
            .env(HELPER_MARKER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut helper = HelperProcess {
            input: child.stdin.take(),
            child,
        };
        let snapshots = snapshot_processes_for_executable(&executable).unwrap();
        let process = snapshots
            .iter()
            .find(|snapshot| snapshot.pid == helper.child.id())
            .expect("synthetic helper process must be present");
        assert!(windows::same_path(&process.image_path, &executable));
        assert!(process.creation_time_100ns > 0);
        assert!(process.user_sid.starts_with("S-1-"));
        assert!(!snapshots.is_empty());
        let current = super::process_snapshot_for_pid(std::process::id())
            .unwrap()
            .unwrap();
        let parents = windows::verified_parents(&[process, &current]).unwrap();
        assert_eq!(parents[0], current.pid);
        assert!(windows::verified_parents(&[process, process]).is_err());
        let mut stale = process.clone();
        stale.creation_time_100ns += 1;
        assert!(windows::verified_parents(&[&current, &stale]).is_err());
        helper.input.take();
        assert!(helper.child.wait().unwrap().success());
        assert!(windows::verified_parents(&[&current, process]).is_err());
    }

    #[test]
    fn short_image_names_are_resolved_even_under_multibyte_directories() {
        assert!(windows::same_path(
            Path::new(r"C:\用户\桌面.exe"),
            Path::new(r"\\?\C:\用户\桌面.exe")
        ));
        let root = tempfile::tempdir().unwrap();
        let image = root.path().join("Native Application Fixture.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &image).unwrap();
        let canonical = image.canonicalize().unwrap();
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        let wide = canonical
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let mut buffer = vec![0u16; 32768];
        // Resolve the launch path independently of the production name lookup.
        let len =
            unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
                as usize;
        assert!((1..buffer.len()).contains(&len));
        let short = std::ffi::OsString::from_wide(&buffer[..len]);
        let mut child = Command::new(short)
            .args(["--exact", "process_snapshot::tests::helper_child"])
            .env(HELPER_MARKER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut helper = HelperProcess {
            input: child.stdin.take(),
            child,
        };
        let live = snapshot_processes_for_executable(&canonical).unwrap();
        let child = live
            .iter()
            .find(|item| item.pid == helper.child.id())
            .unwrap();
        assert_eq!(
            windows::verified_parents(&[child]).unwrap(),
            [std::process::id()]
        );
        helper.input.take();
        assert!(helper.child.wait().unwrap().success());
        assert!(
            snapshot_processes_for_executable(&canonical)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn rejects_noncanonical_or_relative_executable_paths() {
        let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
        let relative = Path::new("bridge-platform-test.exe");
        assert_eq!(
            snapshot_processes_for_executable(relative)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
        let noncanonical = std::path::PathBuf::from(format!(
            "{}\\.\\{}",
            executable.parent().unwrap().display(),
            executable.file_name().unwrap().to_string_lossy()
        ));
        assert!(snapshot_processes_for_executable(&noncanonical).is_err());
    }

    #[test]
    fn returns_empty_only_after_a_successful_scan_with_no_matching_image() {
        let temporary = tempfile::tempdir().unwrap();
        let executable = std::env::current_exe().unwrap();
        let candidate = temporary.path().join("bridge-snapshot-never-started.exe");
        std::fs::copy(executable, &candidate).unwrap();
        let canonical_candidate = candidate.canonicalize().unwrap();
        assert!(
            snapshot_processes_for_executable(&canonical_candidate)
                .unwrap()
                .is_empty()
        );
    }
}

#[cfg(all(test, not(windows)))]
mod non_windows_tests {
    use super::snapshot_processes_for_executable;

    #[test]
    fn unsupported_platform_fails_closed() {
        let error = snapshot_processes_for_executable(std::path::Path::new("/bin/sh")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    }
}
