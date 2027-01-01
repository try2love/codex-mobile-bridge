//! Keep the exact control socket and the original process handle together.
use super::{
    CodexDaemonGeneration, CodexSocketOwner, TimeVal, VerifiedPeer, WaitForSingleObject,
    ensure_process_running, last_winsock_error, open_verified_peer, peer_pid, select, socket_set,
};
use std::{
    io::{self, Read, Write},
    path::Path,
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinSock::{recv, send};

pub struct CodexControl {
    peer: VerifiedPeer,
    deadline: Instant,
}

impl CodexControl {
    pub fn connect(path: &Path, expected: &CodexSocketOwner) -> io::Result<Self> {
        let generation = CodexDaemonGeneration {
            pid: expected.pid,
            creation_token: expected.creation_token.clone(),
        };
        let peer = open_verified_peer(path, Path::new(&expected.image), &generation)?;
        if peer.owner != *expected {
            return Err(io::Error::other("Codex maintenance owner changed"));
        }
        Ok(Self {
            peer,
            deadline: Instant::now() + Duration::from_secs(2),
        })
    }

    pub fn verify_peer(&mut self) -> io::Result<()> {
        if peer_pid(self.peer.socket.0)? != self.peer.owner.pid {
            return Err(io::Error::other("Codex maintenance peer changed"));
        }
        ensure_process_running(self.peer.process.0)?;
        self.deadline = Instant::now() + Duration::from_secs(2);
        Ok(())
    }

    pub fn close_and_wait(self) -> io::Result<()> {
        // The server can wait for the shutdown WebSocket to close. Its PID
        // echo is not evidence of exit. Keep the original handle for the wait.
        drop(self.peer.socket);
        // SAFETY: this query-only process handle stays open until return.
        if unsafe { WaitForSingleObject(self.peer.process.0, 10_000) } != 0 {
            return Err(io::Error::other("共享 CLI 服务退出结果待核对"));
        }
        Ok(())
    }

    fn ready(&self, read: bool) -> io::Result<()> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let timeout = TimeVal {
            seconds: left.as_secs() as i32,
            microseconds: left.subsec_micros() as i32,
        };
        let mut sockets = socket_set(self.peer.socket.0);
        let (readers, writers) = if read {
            (&mut sockets as *mut _, ptr::null_mut())
        } else {
            (ptr::null_mut(), &mut sockets as *mut _)
        };
        // SAFETY: one live nonblocking socket, one stack-allocated fd_set.
        match unsafe { select(0, readers, writers, ptr::null_mut(), &timeout) } {
            1 => Ok(()),
            0 => Err(io::ErrorKind::TimedOut.into()),
            _ => Err(last_winsock_error("Codex control socket wait failed")),
        }
    }
}

impl Read for CodexControl {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.ready(true)?;
        let size = data.len().min(i32::MAX as usize) as i32;
        // SAFETY: data is writable for size bytes, and the peer owns the socket.
        let count = unsafe { recv(self.peer.socket.0, data.as_mut_ptr(), size, 0) };
        usize::try_from(count).map_err(|_| last_winsock_error("Codex control read failed"))
    }
}

impl Write for CodexControl {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.ready(false)?;
        let size = data.len().min(i32::MAX as usize) as i32;
        // SAFETY: data stays readable for the synchronous send.
        let count = unsafe { send(self.peer.socket.0, data.as_ptr(), size, 0) };
        usize::try_from(count).map_err(|_| last_winsock_error("Codex control write failed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
