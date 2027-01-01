use anyhow::{Context, Result};
use bridge_app::{DispatchFailure, LiveSession, RemoteWriter};
use bridge_codex::{Codex, LocalRuntime, PendingCodexThread};
use bridge_domain::{Delivery, DiscoveryHomeSource, Operation};
use bridge_transport::serve_with_creator;
use std::path::PathBuf;
use std::time::Duration;
use uuid::Uuid;

#[cfg(target_os = "linux")]
mod claude_control;
#[cfg(target_os = "linux")]
mod claude_history;
mod creation;
mod cursor_key;
#[cfg(target_os = "linux")]
mod terminal;
mod write_receipts;
#[cfg(target_os = "linux")]
mod wsl_profile;

struct HelperWriter {
    cursor_key: [u8; 32],
    codex: Codex,
    home: PathBuf,
    receipts: write_receipts::WriteReceipts,
}

#[async_trait::async_trait]
impl RemoteWriter for HelperWriter {
    async fn stop(&self, thread: Uuid, turn: String, request: Uuid) -> Result<Delivery> {
        anyhow::ensure!(!request.is_nil(), "invalid stop request identity");
        anyhow::ensure!(
            !turn.trim().is_empty() && turn.len() <= 256 && !turn.chars().any(char::is_control),
            "invalid stop turn identity"
        );
        let runtime = LocalRuntime::discover(&self.home)?;
        let pending = PendingCodexThread::prepare(
            runtime,
            &self.codex,
            thread,
            Duration::from_secs(5),
            Duration::from_secs(10),
        )
        .await?;
        let live = pending
            .attach_loaded()
            .await
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let owner = live.owner().await?;
        let reservation = self.receipts.reserve(&owner, request, &turn)?;
        if let write_receipts::Reservation::Previous(delivery) = reservation {
            live.close().await;
            return Ok(delivery);
        }
        let result = live.stop_loaded_turn(&owner, request, turn.clone()).await;
        live.close().await;
        let delivery = result?;
        if delivery != Delivery::Unknown {
            self.receipts.finish(&owner, request, &turn, delivery)?;
        }
        Ok(delivery)
    }

    async fn send_text(&self, thread: Uuid, request: Uuid, text: String) -> Result<Delivery> {
        anyhow::ensure!(!thread.is_nil(), "invalid send thread identity");
        anyhow::ensure!(!request.is_nil(), "invalid send request identity");
        anyhow::ensure!(
            !text.trim().is_empty()
                && text.len() <= 30 * 1024
                && !text.chars().any(|character| {
                    character.is_control() && !matches!(character, '\n' | '\t')
                }),
            "invalid remote message"
        );
        let runtime = LocalRuntime::discover(&self.home)?;
        let pending = PendingCodexThread::prepare(
            runtime,
            &self.codex,
            thread,
            Duration::from_secs(5),
            Duration::from_secs(10),
        )
        .await?;
        let live = pending
            .attach_loaded()
            .await
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let owner = live.owner().await?;
        let reservation = self.receipts.reserve_send(&owner, request, &text)?;
        if let write_receipts::Reservation::Previous(delivery) = reservation {
            live.close().await;
            return Ok(delivery);
        }
        let result = live
            .dispatch(
                &owner,
                request,
                Operation::Send {
                    text: text.clone(),
                    work_mode: None,
                    skills: Vec::new(),
                    references: Vec::new(),
                    attachments: Vec::new(),
                },
            )
            .await;
        live.close().await;
        let delivery = match result {
            Ok(delivery) => delivery,
            Err(DispatchFailure::NotSent(_)) => Delivery::Rejected,
            Err(DispatchFailure::Unknown(_)) => Delivery::Unknown,
        };
        if delivery != Delivery::Unknown {
            self.receipts
                .finish_send(&owner, request, &text, delivery)?;
        }
        Ok(delivery)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--terminal")) {
        #[cfg(target_os = "linux")]
        return terminal::serve().await;
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("terminal requires a Linux helper");
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--claude-control")) {
        #[cfg(target_os = "linux")]
        return claude_control::serve().await;
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("Claude control requires a Linux helper");
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--claude-history")) {
        #[cfg(target_os = "linux")]
        return claude_history::serve().await;
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("Claude history requires a Linux helper");
    }
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--wsl-profile")) {
        return wsl_profile::serve().await;
    }
    let (home, home_source) = match std::env::var_os("CODEX_HOME") {
        Some(path) => (PathBuf::from(path), DiscoveryHomeSource::Environment),
        None => (
            std::env::var_os("HOME")
                .map(|path| PathBuf::from(path).join(".codex"))
                .context("missing target user home")?,
            DiscoveryHomeSource::Default,
        ),
    };
    let cursor_key = cursor_key::load_or_create()?;
    let codex = Codex::with_history_cursor_key(home.clone(), cursor_key)
        .with_discovery_home_source(home_source);
    let writer = HelperWriter {
        cursor_key,
        codex: codex.clone(),
        home,
        receipts: write_receipts::WriteReceipts::open(&cursor_key::helper_state_dir()?)?,
    };
    serve_with_creator(
        tokio::io::stdin(),
        tokio::io::stdout(),
        &codex,
        Some(&writer),
        Some(&writer),
    )
    .await
}
