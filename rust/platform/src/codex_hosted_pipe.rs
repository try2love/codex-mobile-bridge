//! Local-only, SID-private transport with kernel-derived peer identity. The
//! caller supplies a previously admitted exact process, not a claimed hello PID.
use crate::{
    ProcessSnapshot,
    codex_private::PrivateUser,
    process_snapshot::{process_snapshot_for_pid, verified_parents},
};
use std::path::Path;
use std::{io, os::windows::io::AsRawHandle};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Pipes::{
            GetNamedPipeClientProcessId, GetNamedPipeClientSessionId, GetNamedPipeServerProcessId,
            GetNamedPipeServerSessionId,
        },
        RemoteDesktop::ProcessIdToSessionId,
    },
};
const PREFIX: &str = r"\\.\pipe\cmb-codex-hosted-";
fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "无法核验 Hosted Desktop 私有端点",
    )
}
fn validate_name(name: &str) -> io::Result<()> {
    let id = name
        .strip_prefix(PREFIX)
        .and_then(|id| Uuid::parse_str(id).ok())
        .filter(|id| !id.is_nil());
    if id.is_some_and(|id| format!("{PREFIX}{id}") == name) {
        Ok(())
    } else {
        Err(denied())
    }
}
pub fn hosted_pipe_name() -> String {
    format!("{PREFIX}{}", Uuid::new_v4())
}
pub fn current_hosted_process() -> io::Result<ProcessSnapshot> {
    process_snapshot_for_pid(std::process::id())?.ok_or_else(denied)
}
pub fn create_hosted_pipe(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    validate_name(name)?;
    PrivateUser::current()
        .and_then(|user| user.create_pipe(name, first))
        .map_err(io::Error::other)
}
fn current_session() -> io::Result<u32> {
    let mut session = 0;
    // SAFETY: the output is a live u32 and the PID belongs to this process.
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(session)
}
fn peer(pipe: HANDLE, server: bool) -> io::Result<(u32, u32)> {
    let (mut pid, mut session) = (0, 0);
    // SAFETY: the handle is borrowed from a connected Tokio pipe, and the
    // output integers remain live throughout these kernel queries.
    let ok = unsafe {
        if server {
            GetNamedPipeClientProcessId(pipe, &mut pid) != 0
                && GetNamedPipeClientSessionId(pipe, &mut session) != 0
        } else {
            GetNamedPipeServerProcessId(pipe, &mut pid) != 0
                && GetNamedPipeServerSessionId(pipe, &mut session) != 0
        }
    };
    if !ok {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 || session != current_session()? {
        return Err(denied());
    }
    Ok((pid, session))
}
fn verify_peer(pipe: HANDLE, server: bool, expected: &ProcessSnapshot) -> io::Result<()> {
    let before = peer(pipe, server)?;
    let current = current_hosted_process()?;
    if before.0 != expected.pid || expected.user_sid != current.user_sid {
        return Err(denied());
    }
    let actual = process_snapshot_for_pid(before.0)?.ok_or_else(denied)?;
    if &actual != expected || peer(pipe, server)? != before {
        return Err(denied());
    }
    Ok(())
}
pub fn verify_hosted_client(pipe: &NamedPipeServer, expected: &ProcessSnapshot) -> io::Result<()> {
    PrivateUser::current()
        .and_then(|user| user.verify_pipe(pipe))
        .map_err(io::Error::other)?;
    verify_peer(pipe.as_raw_handle(), true, expected)
}
/// Derive the client PID from the connected kernel object before checking its
/// configured executable; no PID supplied in a JSON hello is used here.
pub fn inspect_hosted_client(
    pipe: &NamedPipeServer,
    executable: &Path,
) -> io::Result<ProcessSnapshot> {
    let (pid, _) = peer(pipe.as_raw_handle(), true)?;
    let expected = process_snapshot_for_pid(pid)?.ok_or_else(denied)?;
    if expected.image_path.canonicalize()? != executable.canonicalize()? {
        return Err(denied());
    }
    verify_hosted_client(pipe, &expected)?;
    Ok(expected)
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedProcess {
    pub process: ProcessSnapshot,
    pub parent_pid: u32,
}
pub fn inspect_hosted_process(pid: u32) -> io::Result<HostedProcess> {
    let process = process_snapshot_for_pid(pid)?.ok_or_else(denied)?;
    verify_session(pid)?;
    let parent_pid = verified_parents(&[&process])?[0];
    Ok(HostedProcess {
        process,
        parent_pid,
    })
}

fn verify_session(pid: u32) -> io::Result<()> {
    let mut session = 0;
    // SAFETY: both the PID and output are checked live OS process data.
    if unsafe { ProcessIdToSessionId(pid, &mut session) } == 0 || session != current_session()? {
        return Err(denied());
    }
    Ok(())
}
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedProcessChain {
    pub app: HostedProcess,
    pub host: Option<HostedProcess>,
    pub adapter: HostedProcess,
    pub native: HostedProcess,
}
impl HostedProcessChain {
    pub fn verify(&self) -> io::Result<()> {
        let current = current_hosted_process()?;
        let parent = self.host.as_ref().unwrap_or(&self.app);
        if self.adapter.parent_pid != parent.process.pid
            || self.native.parent_pid != self.adapter.process.pid
            || self.host.as_ref().is_some_and(|host| {
                host.parent_pid != self.app.process.pid
                    || !host.process.image_path.canonicalize().is_ok_and(|path| {
                        self.app
                            .process
                            .image_path
                            .canonicalize()
                            .is_ok_and(|app| path == app)
                    })
            })
        {
            return Err(denied());
        }
        let chain = [&self.app, &self.adapter, &self.native]
            .into_iter()
            .chain(self.host.iter());
        let mut processes = Vec::with_capacity(4);
        for member in chain.clone() {
            if member.process.user_sid != current.user_sid {
                return Err(denied());
            }
            verify_session(member.process.pid)?;
            processes.push(&member.process);
        }
        for (member, actual_parent) in chain.zip(verified_parents(&processes)?) {
            if member.parent_pid != actual_parent {
                return Err(denied());
            }
        }
        for (parent, child) in [
            (&self.app, parent),
            (parent, &self.adapter),
            (&self.adapter, &self.native),
        ] {
            if parent.process.creation_time_100ns > child.process.creation_time_100ns {
                return Err(denied());
            }
        }
        Ok(())
    }
}
pub fn open_hosted_pipe(name: &str, expected: &ProcessSnapshot) -> io::Result<NamedPipeClient> {
    validate_name(name)?;
    let pipe = ClientOptions::new().open(name)?;
    PrivateUser::current()
        .and_then(|user| user.verify_pipe(&pipe))
        .map_err(io::Error::other)?;
    verify_peer(pipe.as_raw_handle(), false, expected)?;
    Ok(pipe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[tokio::test]
    async fn private_pipe_checks_acl_and_both_kernel_peer_identities() -> io::Result<()> {
        let name = hosted_pipe_name();
        let expected = current_hosted_process()?;
        let server = create_hosted_pipe(&name, true)?;
        assert!(create_hosted_pipe(&name, true).is_err());
        let mut client = open_hosted_pipe(&name, &expected)?;
        server.connect().await?;
        verify_hosted_client(&server, &expected)?;
        let mut wrong = expected.clone();
        wrong.creation_time_100ns = wrong.creation_time_100ns.saturating_add(1);
        assert!(verify_hosted_client(&server, &wrong).is_err());
        client.write_all(b"verified").await?;
        let mut server = server;
        let mut bytes = [0; 8];
        server.read_exact(&mut bytes).await?;
        assert_eq!(&bytes, b"verified");
        Ok(())
    }
    #[tokio::test]
    async fn client_rejects_a_stale_server_generation_before_any_payload() -> io::Result<()> {
        for field in ["pid", "created", "image", "user"] {
            let name = hosted_pipe_name();
            let _server = create_hosted_pipe(&name, true)?;
            let mut wrong = current_hosted_process()?;
            match field {
                "pid" => wrong.pid = wrong.pid.saturating_add(1),
                "created" => {
                    wrong.creation_time_100ns = wrong.creation_time_100ns.saturating_add(1)
                }
                "image" => wrong.image_path = std::env::temp_dir().join("untrusted.exe"),
                _ => wrong.user_sid.push_str("-untrusted"),
            }
            assert!(open_hosted_pipe(&name, &wrong).is_err());
        }
        Ok(())
    }
    #[test]
    fn only_canonical_private_names_are_accepted() {
        assert!(validate_name(&hosted_pipe_name()).is_ok());
        for name in [
            r"\\remote\pipe\cmb-codex-hosted-other",
            r"\\.\pipe\codex-ipc",
            "",
            r"\\.\pipe\cmb-codex-hosted-00000000-0000-0000-0000-000000000000",
        ] {
            assert!(validate_name(name).is_err());
        }
    }
}
