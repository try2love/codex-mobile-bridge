//! Kernel identity for an existing Unix Hosted process and an already connected
//! private stream. This adapter creates neither a listener nor a process.
pub mod application;
pub mod files;
use std::{
    io,
    os::fd::{AsRawFd, BorrowedFd},
    path::PathBuf,
};

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Hosted Unix 进程或私有连接身份已变化",
    )
}
#[cfg(target_os = "macos")]
fn process_error() -> io::Error {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        io::Error::new(io::ErrorKind::NotFound, error)
    } else {
        error
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnixProcess {
    pub pid: u32,
    pub parent_pid: u32,
    pub uid: u32,
    pub start_token: u64,
    pub image_path: PathBuf,
    pub image_object: String,
    pub process_domain: String,
}
impl UnixProcess {
    pub fn inspect(pid: u32) -> io::Result<Self> {
        if pid == 0 || pid > i32::MAX as u32 {
            return Err(denied());
        }
        let before = inspect(pid)?;
        if before.uid != crate::secure_fs::effective_uid() || inspect(pid)? != before {
            return Err(denied());
        }
        Ok(before)
    }
    pub fn current() -> io::Result<Self> {
        Self::inspect(std::process::id())
    }
    pub fn verify(&self) -> io::Result<()> {
        if &Self::inspect(self.pid)? != self {
            return Err(denied());
        }
        Ok(())
    }
    pub fn verify_child_of(&self, parent: &Self) -> io::Result<()> {
        parent.verify()?;
        self.verify()?;
        if self.pid == parent.pid
            || self.parent_pid != parent.pid
            || self.uid != parent.uid
            || self.process_domain != parent.process_domain
            || self.start_token < parent.start_token
        {
            return Err(denied());
        }
        parent.verify()
    }
}

/// The descriptor is borrowed from the connected stream, never from a claimed
/// PID in a hello message. Call again before each admitted control operation.
pub fn verify_peer(stream: BorrowedFd<'_>, expected: &UnixProcess) -> io::Result<()> {
    let before = peer(stream)?;
    if before != (expected.pid, expected.uid) || expected.uid != crate::secure_fs::effective_uid() {
        return Err(denied());
    }
    expected.verify()?;
    if peer(stream)? != before {
        return Err(denied());
    }
    Ok(())
}

pub fn inspect_peer(stream: BorrowedFd<'_>) -> io::Result<UnixProcess> {
    let (pid, uid) = peer(stream)?;
    let process = UnixProcess::inspect(pid)?;
    if process.uid != uid {
        return Err(denied());
    }
    verify_peer(stream, &process)?;
    Ok(process)
}

#[cfg(target_os = "linux")]
fn peer(stream: BorrowedFd<'_>) -> io::Result<(u32, u32)> {
    let mut credentials = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the borrowed descriptor remains live and the buffer/length match ucred.
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            credentials.as_mut_ptr().cast(),
            &mut length,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if length as usize != std::mem::size_of::<libc::ucred>() {
        return Err(denied());
    }
    // SAFETY: getsockopt succeeded and returned the exact initialized structure size.
    let credentials = unsafe { credentials.assume_init() };
    if credentials.pid <= 0 {
        return Err(denied());
    }
    Ok((credentials.pid as u32, credentials.uid))
}

#[cfg(target_os = "macos")]
fn peer(stream: BorrowedFd<'_>) -> io::Result<(u32, u32)> {
    let (mut pid, mut uid, mut gid) = (0 as libc::pid_t, 0, 0);
    let mut length = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: all output pointers refer to live integers of the required C types.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0
        || unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                0,
                libc::LOCAL_PEERPID,
                (&mut pid as *mut libc::pid_t).cast(),
                &mut length,
            )
        } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if pid <= 0 || length as usize != std::mem::size_of::<libc::pid_t>() {
        return Err(denied());
    }
    Ok((pid as u32, uid))
}

#[cfg(target_os = "linux")]
fn inspect(pid: u32) -> io::Result<UnixProcess> {
    use std::{fs, io::Read, os::unix::fs::MetadataExt};
    let root = PathBuf::from(format!("/proc/{pid}"));
    let read = |name: &str| -> io::Result<String> {
        let mut text = String::new();
        fs::File::open(root.join(name))?
            .take(64 * 1024 + 1)
            .read_to_string(&mut text)?;
        if text.len() > 64 * 1024 {
            return Err(denied());
        }
        Ok(text)
    };
    let stat = read("stat")?;
    if !stat.starts_with(&format!("{pid} (")) {
        return Err(denied());
    }
    let closing = stat.rfind(')').ok_or_else(denied)?;
    let fields = stat[closing + 1..].split_whitespace().collect::<Vec<_>>();
    if matches!(fields.first().copied(), None | Some("Z" | "X")) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Hosted 进程已退出"));
    }
    let parent_pid = fields
        .get(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(denied)?;
    let start_token = fields
        .get(19)
        .and_then(|s| s.parse().ok())
        .filter(|n| *n > 0)
        .ok_or_else(denied)?;
    let status = read("status")?;
    let users = status
        .lines()
        .find_map(|s| s.strip_prefix("Uid:"))
        .ok_or_else(denied)?
        .split_whitespace()
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| denied())?;
    let uid = crate::secure_fs::effective_uid();
    if users.len() != 4 || users.iter().any(|value| *value != uid) {
        return Err(denied());
    }
    let executable = root.join("exe");
    let image_path = fs::read_link(&executable)?;
    if !image_path.is_absolute() || image_path.canonicalize()? != image_path {
        return Err(denied());
    }
    let mapped = fs::metadata(executable)?;
    let disk = fs::metadata(&image_path)?;
    if !mapped.is_file() || mapped.dev() != disk.dev() || mapped.ino() != disk.ino() {
        return Err(denied());
    }
    let namespace = fs::read_link(root.join("ns/pid"))?;
    if namespace != fs::read_link("/proc/self/ns/pid")? {
        return Err(denied());
    }
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let boot = uuid::Uuid::parse_str(boot.trim()).map_err(|_| denied())?;
    if boot.is_nil() {
        return Err(denied());
    }
    let image_object = format!(
        "unix:{}:{}:{}:{}:{}",
        mapped.dev(),
        mapped.ino(),
        mapped.len(),
        mapped.mtime(),
        mapped.mtime_nsec()
    );
    Ok(UnixProcess {
        pid,
        parent_pid,
        uid,
        start_token,
        image_path,
        image_object,
        process_domain: format!("linux:{boot}:{}", namespace.to_string_lossy()),
    })
}

#[cfg(target_os = "macos")]
fn inspect(pid: u32) -> io::Result<UnixProcess> {
    use std::{
        ffi::CStr,
        os::unix::{ffi::OsStrExt, fs::MetadataExt},
    };
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>();
    // SAFETY: libproc receives a correctly sized writable proc_bsdinfo buffer.
    let copied = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size as i32,
        )
    };
    if copied != size as i32 {
        return Err(process_error());
    }
    // SAFETY: the preceding call initialized the entire structure.
    let info = unsafe { info.assume_init() };
    let uid = crate::secure_fs::effective_uid();
    if info.pbi_pid != pid
        || info.pbi_uid != uid
        || info.pbi_ruid != uid
        || info.pbi_svuid != uid
        || info.pbi_status == libc::SZOMB
        || info.pbi_start_tvusec >= 1_000_000
    {
        return Err(denied());
    }
    let start_token = info
        .pbi_start_tvsec
        .checked_mul(1_000_000)
        .and_then(|n| n.checked_add(info.pbi_start_tvusec))
        .filter(|n| *n > 0)
        .ok_or_else(denied)?;
    let mut bytes = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is live for its full advertised capacity.
    let copied =
        unsafe { libc::proc_pidpath(pid as i32, bytes.as_mut_ptr().cast(), bytes.len() as u32) };
    if copied <= 0 || copied as usize >= bytes.len() {
        return Err(process_error());
    }
    let path = CStr::from_bytes_until_nul(&bytes).map_err(|_| denied())?;
    let image_path = PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes()));
    if !image_path.is_absolute() || image_path.canonicalize()? != image_path {
        return Err(denied());
    }
    let mut boot = std::mem::MaybeUninit::<libc::timeval>::uninit();
    let mut length = std::mem::size_of::<libc::timeval>();
    // SAFETY: kern.boottime returns timeval and the buffer has that exact size.
    if unsafe {
        libc::sysctlbyname(
            c"kern.boottime".as_ptr(),
            boot.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if length != std::mem::size_of::<libc::timeval>() {
        return Err(denied());
    }
    // SAFETY: sysctlbyname initialized the complete checked-size timeval.
    let boot = unsafe { boot.assume_init() };
    let image = std::fs::metadata(&image_path)?;
    let image_object = format!(
        "unix:{}:{}:{}:{}:{}",
        image.dev(),
        image.ino(),
        image.len(),
        image.mtime(),
        image.mtime_nsec()
    );
    Ok(UnixProcess {
        pid,
        parent_pid: info.pbi_ppid,
        uid,
        start_token,
        image_path,
        image_object,
        process_domain: format!("darwin:{}:{}", boot.tv_sec, boot.tv_usec),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kernel_identity_rejects_changed_process_fields() -> io::Result<()> {
        let process = UnixProcess::current()?;
        assert_eq!(process.pid, std::process::id());
        assert_eq!(process.image_path, std::env::current_exe()?.canonicalize()?);
        process.verify()?;
        for field in 0..7 {
            let mut changed = process.clone();
            match field {
                0 => changed.pid = 0,
                1 => changed.parent_pid = changed.parent_pid.saturating_add(1),
                2 => changed.uid = changed.uid.wrapping_add(1),
                3 => changed.start_token = changed.start_token.saturating_add(1),
                4 => changed.image_path.push("changed"),
                5 => changed.process_domain.push_str(":changed"),
                _ => changed.image_object.push_str(":changed"),
            }
            assert!(
                changed.verify().is_err(),
                "changed field {field} was accepted"
            );
        }
        assert!(process.verify_child_of(&process).is_err());
        Ok(())
    }
    #[test]
    fn child_chain_requires_live_exact_parent_and_stops_after_exit() -> anyhow::Result<()> {
        use anyhow::Context;
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let parent = UnixProcess::current().context("parent snapshot")?;
        let mut child = Child(std::process::Command::new("/bin/sleep").arg("30").spawn()?);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let executable = PathBuf::from("/bin/sleep").canonicalize()?;
        let process = loop {
            if let Ok(process) = UnixProcess::inspect(child.0.id())
                && process.image_path == executable
            {
                break process;
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "spawned child snapshot did not stabilize"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        process
            .verify_child_of(&parent)
            .context("live child chain")?;
        let mut wrong = parent.clone();
        wrong.start_token += 1;
        assert!(process.verify_child_of(&wrong).is_err());
        child.0.kill()?;
        child.0.wait()?;
        assert!(process.verify().is_err());
        Ok(())
    }
}
