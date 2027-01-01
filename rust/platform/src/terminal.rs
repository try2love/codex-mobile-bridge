//! Linux controlling terminals. Only the supervisor owns and reaps the session leader.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, CString},
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

pub struct Login {
    pub home: PathBuf,
    pub shell: PathBuf,
}

pub fn login() -> Result<Login> {
    let mut buffer = vec![0u8; 65536];
    let mut user = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // The strings live in buffer and are copied before returning.
    unsafe {
        let uid = libc::getuid();
        let status = libc::getpwuid_r(
            uid,
            user.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        );
        ensure!(status == 0 && found == user.as_mut_ptr());
        let user = user.assume_init();
        ensure!(user.pw_uid == uid && !user.pw_dir.is_null() && !user.pw_shell.is_null());
        let home = PathBuf::from(CStr::from_ptr(user.pw_dir).to_str()?);
        let shell = CStr::from_ptr(user.pw_shell).to_str()?;
        let shell = PathBuf::from(if shell.is_empty() { "/bin/sh" } else { shell });
        ensure!(shell.is_absolute() && shell.is_file() && executable(&shell));
        Ok(Login { home, shell })
    }
}

pub fn executable(path: &Path) -> bool {
    CString::new(path.as_os_str().as_bytes())
        .is_ok_and(|name| unsafe { libc::access(name.as_ptr(), libc::X_OK) == 0 })
}

fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn resize(master: &File, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    checked(unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &size) })?;
    Ok(())
}

fn poll(fd: RawFd, events: i16, milliseconds: i32) -> io::Result<bool> {
    let mut descriptor = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    match checked(unsafe { libc::poll(&mut descriptor, 1, milliseconds) }) {
        Ok(count) => Ok(count > 0),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(false),
        Err(error) => Err(error),
    }
}

pub struct Master {
    file: File,
    leader: libc::pid_t,
}

impl Master {
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        resize(&self.file, cols, rows)
    }

    pub fn foreground_directory(&self) -> Result<PathBuf> {
        let foreground = || unsafe { libc::tcgetpgrp(self.file.as_raw_fd()) };
        ensure!(foreground() == self.leader);
        let directory = fs::read_link(format!("/proc/{}/cwd", self.leader))?;
        ensure!(directory.is_absolute() && directory.is_dir() && foreground() == self.leader);
        Ok(directory)
    }

    pub fn write(&self, mut data: &[u8]) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !data.is_empty() {
            ensure!(Instant::now() < deadline, "终端输入超时");
            match (&self.file).write(data) {
                Ok(0) => anyhow::bail!("终端已关闭"),
                Ok(sent) => data = &data[sent..],
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    poll(self.file.as_raw_fd(), libc::POLLOUT, 100)?;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// A timeout lets the supervisor check cancellation and expiry. Zero means EOF.
    pub fn read(&self, buffer: &mut [u8]) -> io::Result<Option<usize>> {
        if !poll(self.file.as_raw_fd(), libc::POLLIN, 200)? {
            return Ok(None);
        }
        match (&self.file).read(buffer) {
            Ok(count) => Ok(Some(count)),
            Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(Some(0)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

/// A child which is the leader of its own session. Hold it until all members exit.
pub struct SessionLeader {
    child: Child,
    finished: bool,
}

pub use SessionLeader as Shell;

impl SessionLeader {
    pub(crate) fn from_leader(child: Child) -> Self {
        Self {
            child,
            finished: false,
        }
    }

    pub(crate) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn open(login: &Login, cwd: &Path, cols: u16, rows: u16) -> Result<(Self, Master)> {
        ensure!(cwd.is_absolute() && cwd.is_dir());
        // Open both ends atomically close-on-exec. TIOCGPTPEER opens the slave
        // belonging to this master even if /dev/pts differs across namespaces.
        let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        let (master, slave) = unsafe {
            let fd = checked(libc::posix_openpt(flags | libc::O_NONBLOCK))?;
            let master = File::from_raw_fd(fd);
            checked(libc::grantpt(fd))?;
            checked(libc::unlockpt(fd))?;
            let peer = checked(libc::ioctl(fd, libc::TIOCGPTPEER, flags))?;
            (master, File::from_raw_fd(peer))
        };
        resize(&master, cols, rows)?;
        let mut command = Command::new(&login.shell);
        command
            .args(["-l", "-i"])
            .current_dir(cwd)
            .env("SHELL", &login.shell)
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env_remove("NO_COLOR")
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave);
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty());
        if !locale.is_some_and(|value| {
            value
                .to_ascii_lowercase()
                .replace(['-', '_'], "")
                .contains("utf8")
        }) {
            command.env_remove("LC_ALL").env("LC_CTYPE", "C.UTF-8");
        }
        // Only signal/session syscalls between fork and exec. The detached CLI
        // ignores SIGHUP, whereas a terminal must honour its controlling tty.
        unsafe {
            command.pre_exec(|| {
                if libc::signal(libc::SIGHUP, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
                checked(libc::setsid())?;
                checked(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
                Ok(())
            });
        }
        let child = command.spawn().context("无法启动交互终端")?;
        let leader = child.id() as libc::pid_t;
        Ok((
            Self::from_leader(child),
            Master {
                file: master,
                leader,
            },
        ))
    }

    // Leave the leader waitable until its session has been cleaned up. Its PID
    // cannot be recycled while we are checking membership in that session.
    pub fn exited(&self) -> io::Result<bool> {
        unsafe {
            let mut info = std::mem::zeroed::<libc::siginfo_t>();
            checked(libc::waitid(
                libc::P_PID,
                self.child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            ))?;
            Ok(info.si_pid() != 0)
        }
    }

    fn signal_members(&self, signal: libc::c_int) {
        let Ok(processes) = fs::read_dir("/proc") else {
            return;
        };
        let leader = self.child.id() as libc::pid_t;
        for entry in processes.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<libc::pid_t>() else {
                continue;
            };
            // Pin each process before the final SID check. A numeric foreground
            // process group can disappear and be reused during shutdown.
            unsafe {
                if libc::getsid(pid) != leader {
                    continue;
                }
                let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
                if fd < 0 {
                    continue;
                }
                let pin = File::from_raw_fd(fd);
                if libc::getsid(pid) == leader {
                    libc::syscall(
                        libc::SYS_pidfd_send_signal,
                        pin.as_raw_fd(),
                        signal,
                        std::ptr::null::<libc::siginfo_t>(),
                        0,
                    );
                }
            }
        }
    }

    pub fn finish(mut self) -> io::Result<Option<i32>> {
        self.signal_members(libc::SIGHUP);
        self.signal_members(libc::SIGCONT);
        let deadline = Instant::now() + Duration::from_secs(1);
        while !self.exited()? && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.signal_members(libc::SIGKILL);
        let _ = self.child.kill();
        let status = self.child.wait()?;
        self.finished = true;
        Ok(status.code())
    }
}

impl Drop for SessionLeader {
    fn drop(&mut self) {
        if !self.finished {
            self.signal_members(libc::SIGKILL);
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
