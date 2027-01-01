use anyhow::Result;
use bridge_providers::terminals::command::Commands;
use serde_json::Value;
use std::path::Path;
use uuid::Uuid;

pub(crate) fn permitted(
    service: &crate::server::Gateway,
    client: crate::auth::RequestClient,
    owner: &str,
) -> bool {
    !service.shutdown.is_cancelled()
        && crate::workspace::local_access(service)
        && service.auth.permitted(client.address)
        && service.auth.active_owner(owner)
}

#[cfg(target_os = "linux")]
pub(crate) mod pty;
#[cfg(target_os = "linux")]
pub(crate) mod remote;

#[cfg(target_os = "linux")]
const MAX_ACTIVE: usize = 16;
#[cfg(target_os = "linux")]
const MAX_ACTIVE_PER_OWNER: usize = 4;
#[cfg(target_os = "linux")]
const MAX_RECORDED: usize = 4096;

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct JobKey {
    owner: String,
    thread: Uuid,
    id: Uuid,
}

#[derive(Default)]
pub(crate) struct TerminalManager {
    commands: Commands,
    #[cfg(target_os = "linux")]
    pub(crate) pty: pty::Sessions,
    #[cfg(target_os = "linux")]
    pub(crate) remote: remote::Sessions,
}

impl TerminalManager {
    pub(crate) async fn revision(
        &self,
        owner: &str,
        thread: Uuid,
        id: Uuid,
        pty: bool,
    ) -> Option<u64> {
        if pty {
            #[cfg(target_os = "linux")]
            return self.pty.revision(&JobKey {
                owner: owner.to_owned(),
                thread,
                id,
            });
            #[cfg(not(target_os = "linux"))]
            return None;
        }
        self.commands.revision(owner, thread, id).await
    }

    pub(crate) async fn start(
        &self,
        owner: &str,
        thread: Uuid,
        id: Uuid,
        root: &Path,
        command: &str,
        authorized: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Result<Value> {
        self.commands
            .start(owner, thread, id, root, command, authorized)
            .await
    }

    pub(crate) async fn read(
        &self,
        owner: &str,
        thread: Uuid,
        id: Uuid,
        after: u64,
        wait_ms: u64,
    ) -> Result<Value> {
        self.commands.read(owner, thread, id, after, wait_ms).await
    }

    pub(crate) async fn stop(
        &self,
        owner: &str,
        thread: Uuid,
        id: Uuid,
        after: u64,
    ) -> Result<Value> {
        self.commands.stop(owner, thread, id).await?;
        self.commands.read(owner, thread, id, after, 0).await
    }

    pub(crate) async fn stop_all(&self, shutdown: bool) {
        self.commands.stop_all(shutdown).await;
        #[cfg(target_os = "linux")]
        self.pty.stop_all(shutdown).await;
        #[cfg(target_os = "linux")]
        self.remote.stop_all(shutdown).await;
    }

    pub(crate) async fn shutdown(&self) {
        self.stop_all(true).await;
    }
}
