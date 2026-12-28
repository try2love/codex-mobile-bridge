//! Passive mode exits before opening Codex, its cursor key or any write journal.
use crate::wsl_profile::{linux_user, verified_directory, windows_path};
use anyhow::{Context, Result, ensure};
use bridge_claude::ClaudeCliStore;
use bridge_transport::{
    ClaudePage, ClaudeRead, ClaudeSnapshot, serve_claude_history, validate_claude_snapshot,
};
use sha2::{Digest, Sha256};
use std::{env, os::unix::fs::MetadataExt, path::PathBuf};

pub(super) struct Profile {
    path: PathBuf,
    uid: u32,
    user: String,
    wsl: bool,
}

impl Profile {
    pub fn selected() -> Result<Self> {
        let args: Vec<_> = env::args_os().skip(2).collect();
        let uid = unsafe { libc::getuid() };
        ensure!(uid == unsafe { libc::geteuid() });
        let (user, home) = linux_user(uid)?;
        let (profile, wsl) = match args.as_slice() {
            [] => {
                let directory = env::var_os("CLAUDE_CONFIG_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".claude"));
                (directory, false)
            }
            [expected_user, directory] if expected_user.to_str() == Some(&user) => {
                (PathBuf::from(directory), true)
            }
            _ => anyhow::bail!("invalid Claude history target"),
        };
        Ok(Self {
            path: profile,
            uid,
            user,
            wsl,
        })
    }

    pub fn store(&self, target: &str) -> Result<(ClaudeCliStore, String)> {
        let (directory, before) = verified_directory(&self.path, self.uid)?;
        ensure!(directory.as_os_str() == self.path.as_os_str());
        if self.wsl {
            ensure!(!directory.starts_with("/mnt"));
        }
        let identity = serde_json::to_vec(&(
            "claude-profile-v1",
            self.wsl,
            &self.user,
            self.uid,
            &directory,
            before.dev(),
            before.ino(),
        ))?;
        let origin = format!("remote-{target}-{:x}", Sha256::digest(identity));
        Ok((ClaudeCliStore::new(directory, &origin), origin))
    }

    pub async fn mapping(&self) -> Result<Option<String>> {
        if self.wsl {
            Ok(Some(windows_path(&self.path).await?))
        } else {
            Ok(None)
        }
    }
}

pub async fn serve() -> Result<()> {
    let profile = Profile::selected()?;
    serve_claude_history(
        tokio::io::stdin(),
        tokio::io::stdout(),
        async move |target, query| {
            let (store, origin) = profile.store(&target)?;
            let windows_directory = profile.mapping().await?;
            let page = match &query {
                ClaudeRead::List {} => ClaudePage::List(store.list()?),
                ClaudeRead::History { id, before, limit } => {
                    store.session_uuid(id).context("Claude profile changed")?;
                    let detail = store.saved_history(id, before.as_deref(), *limit)?;
                    ClaudePage::History {
                        session: Box::new(detail.session),
                        messages: detail.messages,
                        turns: detail.turns,
                        history: detail.history,
                    }
                }
                ClaudeRead::Sync { id, before, limit } => {
                    store.session_uuid(id).context("Claude profile changed")?;
                    match store.sync_history(id, before.as_deref(), *limit) {
                        Ok(sync) => ClaudePage::Sync(Box::new(sync)),
                        Err(_) if before.is_some() => ClaudePage::Changed,
                        Err(error) => return Err(error),
                    }
                }
            };
            ensure!(profile.store(&target)?.1 == origin);
            let snapshot = ClaudeSnapshot {
                origin,
                windows_directory,
                page,
            };
            validate_claude_snapshot(&snapshot, &target, &query)?;
            Ok(snapshot)
        },
    )
    .await
}
