use std::io;

pub fn process_generation_matches(
    pid: u32,
    start_token: &str,
    domain: Option<&str>,
) -> io::Result<bool> {
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "process ID must be nonzero",
        ));
    }

    #[cfg(windows)]
    {
        windows::process_generation_matches(pid, start_token, domain)
    }

    #[cfg(target_os = "linux")]
    {
        linux::process_generation_matches(pid, start_token, domain)
    }

    #[cfg(target_os = "macos")]
    {
        macos::process_generation_matches(pid, start_token, domain)
    }

    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (pid, start_token, domain);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "process generation checks are unavailable on this platform",
        ))
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::process_start_token;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs;

    pub(super) fn process_generation_matches(
        pid: u32,
        start_token: &str,
        domain: Option<&str>,
    ) -> io::Result<bool> {
        let Some(domain) = domain else {
            return Ok(false);
        };
        if !valid_start_token(start_token) {
            return Ok(false);
        }

        let Some((machine_id, namespace)) = parse_domain(domain) else {
            return Ok(false);
        };
        let current_machine_id = fs::read_to_string("/etc/machine-id")?;
        let current_machine_id = current_machine_id.trim();
        if !valid_machine_id(current_machine_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "local machine identity is malformed",
            ));
        }
        let current_namespace = fs::read_link("/proc/self/ns/pid")?;
        let current_namespace = current_namespace.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "local process namespace identity is malformed",
            )
        })?;
        if machine_id != current_machine_id || namespace != current_namespace {
            return Ok(false);
        }

        match process_start_token(pid) {
            Ok(current_token) => Ok(current_token == start_token),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn valid_start_token(token: &str) -> bool {
        !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_digit())
    }

    fn valid_machine_id(machine_id: &str) -> bool {
        machine_id.len() == 32 && machine_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    fn parse_domain(domain: &str) -> Option<(&str, &str)> {
        let body = domain.strip_prefix("linux:")?;
        let (machine_id, namespace) = body.split_once(':')?;
        let namespace_id = namespace.strip_prefix("pid:[")?.strip_suffix(']')?;
        if !valid_machine_id(machine_id)
            || namespace_id.is_empty()
            || !namespace_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        Some((machine_id, namespace))
    }

    pub(crate) fn process_start_token(pid: u32) -> io::Result<String> {
        let text = fs::read_to_string(format!("/proc/{pid}/stat"))?;
        if !text.starts_with(&format!("{pid} (")) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process stat record has an unexpected PID",
            ));
        }
        let closing = text.rfind(')').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "process stat record is malformed",
            )
        })?;
        let fields = text[closing + 1..].split_whitespace().collect::<Vec<_>>();
        let start_token = fields.get(19).copied().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "process start token is missing")
        })?;
        if !valid_start_token(start_token) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process start token is malformed",
            ));
        }
        Ok(start_token.to_owned())
    }

    #[cfg(any(test, feature = "test-process-generation"))]
    pub(super) fn current_start_token() -> String {
        process_start_token(std::process::id()).unwrap()
    }

    #[cfg(any(test, feature = "test-process-generation"))]
    pub(super) fn current_domain() -> String {
        let machine_id = fs::read_to_string("/etc/machine-id").unwrap();
        let namespace = fs::read_link("/proc/self/ns/pid").unwrap();
        format!(
            "linux:{}:{}",
            machine_id.trim(),
            namespace.to_string_lossy()
        )
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    const PS_TIMEOUT: Duration = Duration::from_secs(3);

    pub(super) fn process_generation_matches(
        pid: u32,
        start_token: &str,
        domain: Option<&str>,
    ) -> io::Result<bool> {
        if domain != Some("darwin") {
            return Ok(false);
        }
        let Some(expected) = normalize_start_token(start_token) else {
            return Ok(false);
        };
        let Some(pid) = i32::try_from(pid).ok() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "process ID is outside the macOS PID range",
            ));
        };
        if !process_is_live(pid)? {
            return Ok(false);
        }

        match process_start_token(pid) {
            Ok(current) => Ok(current == expected),
            Err(error) => {
                if !process_is_live(pid)? {
                    Ok(false)
                } else {
                    Err(error)
                }
            }
        }
    }

    fn process_is_live(pid: i32) -> io::Result<bool> {
        if unsafe { libc::kill(pid, 0) } == 0 {
            return Ok(true);
        }
        match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => Ok(false),
            Some(libc::EPERM) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "process liveness cannot be verified",
            )),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn normalize_start_token(token: &str) -> Option<String> {
        let fields = token.split_whitespace().collect::<Vec<_>>();
        (fields.len() == 5).then(|| fields.join(" "))
    }

    fn process_start_token(pid: i32) -> io::Result<String> {
        let mut child = Command::new("/bin/ps")
            .arg("-p")
            .arg(pid.to_string())
            .arg("-o")
            .arg("lstart=")
            .env_clear()
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let started = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                let output = child.wait_with_output()?;
                if !status.success() {
                    return Err(io::Error::other("ps could not inspect the process"));
                }
                let stdout = String::from_utf8(output.stdout).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "ps output is not UTF-8")
                })?;
                let token = normalize_start_token(&stdout).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "ps start token is malformed")
                })?;
                return Ok(token);
            }
            if started.elapsed() >= PS_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "ps process inspection timed out",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(any(test, feature = "test-process-generation"))]
    pub(super) fn current_start_token() -> String {
        process_start_token(std::process::id() as i32).unwrap()
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, FILETIME, GetLastError, WAIT_FAILED, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        WaitForSingleObject,
    };

    struct ProcessHandle(*mut c_void);

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub(super) fn process_generation_matches(
        pid: u32,
        start_token: &str,
        domain: Option<&str>,
    ) -> io::Result<bool> {
        if domain.is_some() {
            return Ok(false);
        }
        let Some(expected) = parse_start_token(start_token) else {
            return Ok(false);
        };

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
                return Ok(false);
            }
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let process = ProcessHandle(process);
        match wait_status(process.0)? {
            ProcessStatus::Exited => return Ok(false),
            ProcessStatus::Running => {}
        }
        let current = match creation_token(process.0) {
            Ok(token) => token,
            Err(error) => {
                if matches!(wait_status(process.0), Ok(ProcessStatus::Exited)) {
                    return Ok(false);
                }
                return Err(error);
            }
        };
        if matches!(wait_status(process.0)?, ProcessStatus::Exited) {
            return Ok(false);
        }
        Ok(current == expected)
    }

    #[derive(Clone, Copy)]
    enum ProcessStatus {
        Running,
        Exited,
    }

    fn wait_status(process: *mut c_void) -> io::Result<ProcessStatus> {
        match unsafe { WaitForSingleObject(process, 0) } {
            WAIT_OBJECT_0 => Ok(ProcessStatus::Exited),
            WAIT_TIMEOUT => Ok(ProcessStatus::Running),
            WAIT_FAILED => Err(io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32
            )),
            _ => Err(io::Error::other("process wait status is invalid")),
        }
    }

    fn creation_token(process: *mut c_void) -> io::Result<u64> {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) }
            == 0
        {
            return Err(io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32
            ));
        }
        let token = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        if token == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process creation token is invalid",
            ));
        }
        Ok(token)
    }

    fn parse_start_token(token: &str) -> Option<u64> {
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let parsed = token.parse::<u64>().ok()?;
        (parsed > 0 && parsed.to_string() == token).then_some(parsed)
    }

    #[cfg(any(test, feature = "test-process-generation"))]
    pub(super) fn current_start_token() -> String {
        let process = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                std::process::id(),
            )
        };
        assert!(!process.is_null());
        let process = ProcessHandle(process);
        creation_token(process.0).unwrap().to_string()
    }
}

#[cfg(any(test, feature = "test-process-generation"))]
pub fn test_process_generation() -> (String, Option<String>) {
    #[cfg(target_os = "linux")]
    return (linux::current_start_token(), Some(linux::current_domain()));
    #[cfg(target_os = "macos")]
    return (macos::current_start_token(), Some("darwin".to_owned()));
    #[cfg(windows)]
    return (windows::current_start_token(), None);
}

#[cfg(test)]
mod tests {
    use super::process_generation_matches;

    #[cfg(target_os = "linux")]
    use super::linux;
    #[cfg(target_os = "macos")]
    use super::macos;
    #[cfg(windows)]
    use super::windows;

    #[test]
    fn matches_the_current_process_generation() {
        let (token, domain) = super::test_process_generation();

        assert!(process_generation_matches(std::process::id(), &token, domain.as_deref()).unwrap());
    }

    #[test]
    fn rejects_a_wrong_start_token() {
        #[cfg(target_os = "linux")]
        let (token, domain) = ("0".to_owned(), Some(linux::current_domain()));
        #[cfg(target_os = "macos")]
        let (token, domain) = (
            "Mon Jan 1 00:00:00 2001".to_owned(),
            Some("darwin".to_owned()),
        );
        #[cfg(windows)]
        let (token, domain) = ("1".to_owned(), None::<String>);

        assert!(
            !process_generation_matches(std::process::id(), &token, domain.as_deref()).unwrap()
        );
    }

    #[test]
    fn rejects_a_wrong_domain() {
        #[cfg(target_os = "linux")]
        let (token, domain) = (
            linux::current_start_token(),
            "linux:00000000000000000000000000000000:pid:[1]".to_owned(),
        );
        #[cfg(target_os = "macos")]
        let (token, domain) = (macos::current_start_token(), "not-darwin".to_owned());
        #[cfg(windows)]
        let (token, domain) = (windows::current_start_token(), "windows".to_owned());

        assert!(!process_generation_matches(std::process::id(), &token, Some(&domain)).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn returns_false_for_a_confirmed_missing_pid() {
        assert!(
            !process_generation_matches(u32::MAX, "1", Some(&linux::current_domain())).unwrap()
        );
    }
}
