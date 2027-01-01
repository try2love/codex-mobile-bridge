//! The managed Windows control endpoint is distinct from the ordinary RPC
//! connection. Never invoke daemon stop/restart, which can escalate on timeout.
use crate::LocalRuntime;
use anyhow::{Result, ensure};
use bridge_platform::CodexSocketOwner;
use std::path::{Path, PathBuf};

const UNAVAILABLE: &str = "请先正常退出共享 CLI 服务，再刷新接入列表";

pub fn supports_drain(home: &Path, owner: &CodexSocketOwner) -> bool {
    let names = ["CODEX_DAEMON_SHUTDOWN_SOCKET", "CODEX_HOME", "USERPROFILE"].map(String::from);
    let Ok(values) = bridge_platform::read_verified_codex_environment(owner, &names) else {
        return false;
    };
    let directory = values.get("CODEX_HOME").map(PathBuf::from).or_else(|| {
        values
            .get("USERPROFILE")
            .map(|root| Path::new(root).join(".codex"))
    });
    values
        .get("CODEX_DAEMON_SHUTDOWN_SOCKET")
        .is_some_and(|flag| flag == "1")
        && directory.is_some_and(|path| {
            path.is_absolute()
                && path.canonicalize().is_ok_and(|actual| {
                    home.canonicalize().is_ok_and(|expected| actual == expected)
                })
        })
}

pub struct DaemonDrain {
    #[cfg(target_arch = "x86_64")]
    maintenance: bridge_platform::CodexMaintenance,
    runtime: LocalRuntime,
    owner: CodexSocketOwner,
}

impl DaemonDrain {
    pub fn acquire(home: &Path, expected: &CodexSocketOwner) -> Result<Self> {
        let runtime = LocalRuntime::discover(home)?;
        ensure!(
            runtime.managed_daemon()? == *expected && supports_drain(home, expected),
            UNAVAILABLE
        );
        Ok(Self {
            #[cfg(target_arch = "x86_64")]
            maintenance: bridge_platform::CodexMaintenance::acquire(home, expected)?,
            runtime,
            owner: expected.clone(),
        })
    }

    // Executed on the blocking account worker. Keep both locks until the
    // caller has installed and verified the two account files.
    pub fn request(&self, checkpoint: impl FnOnce() -> Result<()>) -> Result<()> {
        ensure!(self.runtime.managed_daemon()? == self.owner, UNAVAILABLE);
        #[cfg(not(target_arch = "x86_64"))]
        {
            let _ = checkpoint;
            anyhow::bail!(UNAVAILABLE);
        }
        #[cfg(target_arch = "x86_64")]
        {
            use tungstenite::{Message, client::client_with_config, protocol::WebSocketConfig};
            let channel =
                bridge_platform::CodexControl::connect(self.runtime.socket_path(), &self.owner)?;
            let config = WebSocketConfig::default()
                .max_frame_size(Some(10))
                .max_message_size(Some(10));
            let (mut socket, _) =
                client_with_config("ws://localhost/daemon/shutdown", channel, Some(config))
                    .map_err(|_| anyhow::anyhow!(UNAVAILABLE))?;
            socket.get_mut().verify_peer()?;
            ensure!(
                supports_drain(self.runtime.home(), &self.owner),
                UNAVAILABLE
            );
            checkpoint()?;
            self.maintenance.record_shutdown()?;
            socket.get_mut().verify_peer()?;
            let pid = self.owner.pid.to_string();
            if socket.send(Message::text(pid.clone())).is_ok()
                && matches!(socket.read(), Ok(Message::Text(ack)) if ack == pid)
            {
                let _ = socket.close(None);
            }
            // Once the request may have left the socket, even a missing or
            // malformed acknowledgment only permits observing this handle.
            socket.into_inner().close_and_wait()?;
            Ok(())
        }
    }
}
