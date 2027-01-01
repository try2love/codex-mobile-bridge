//! Explicit Windows Codex account choices. A list ticket binds the two native
//! files and the private archive. The renderer cannot supply a directory or key.
mod files;
mod live;
mod saved;
#[cfg(test)]
mod tests;
mod transaction;

use super::{
    Action, CHANGED, Change, ClientProfiles, Document, FileIdentity, Journal, Reviews, Source,
    Staged, UNKNOWN, identity,
};
use crate::desktop::{Console, api_accounts::scope};
use anyhow::{Context, Result, bail, ensure};
use bridge_storage::{ApiArchiveChange, LegacyAccountManagement, read_legacy_account_management};
use files::{Hashes, Image, Snapshot, Stamp};
pub(in crate::desktop) use saved::Choices;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use uuid::Uuid;

const STOPPED: &str = "请先正常退出 Codex 桌面应用、CLI 和后台服务，再刷新接入列表";
const MANAGED: &str = "请核对 Codex 的接入管理方式和原生配置";
const PENDING: &str = "请先核对未完成的 Codex 操作";

#[derive(Serialize, Deserialize)]
struct Selection {
    original: Image,
    native_id: String,
    active_id: String,
    applied: Hashes,
    #[serde(default)]
    saved: Option<saved::Binding>,
}

impl Selection {
    fn read(journal: &Journal, key: [u8; 32]) -> Result<Option<Self>> {
        journal
            .codex_selection(key)?
            .map(|bytes| serde_json::from_slice(&bytes).context(CHANGED))
            .transpose()
    }
}

pub(super) struct Review {
    stamp: Stamp,
    selection: Option<[u8; 32]>,
    saved: Choices,
    live: Option<Box<live::Review>>,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Switch {
        id: String,
        request_id: Uuid,
        confirmed: bool,
        tasks_confirmed: bool,
        sync_local_cli: bool,
        shared_daemon_confirmed: bool,
        #[serde(default)]
        drain_confirmed: bool,
    },
    Recover {
        request_id: Uuid,
        confirmed: bool,
        tasks_confirmed: bool,
    },
}

fn parse(request: Value) -> Result<(Action, bool)> {
    match serde_json::from_value(request).context("Codex 切换请求无效")? {
        Request::Switch {
            id,
            request_id,
            confirmed: true,
            tasks_confirmed: true,
            sync_local_cli: true,
            shared_daemon_confirmed: true,
            drain_confirmed,
        } => Ok((
            Action {
                request: request_id,
                kind: Change::Switch { id },
            },
            drain_confirmed,
        )),
        Request::Recover {
            request_id,
            confirmed: true,
            tasks_confirmed: true,
        } => Ok((
            Action {
                request: request_id,
                kind: Change::Recover,
            },
            false,
        )),
        _ => bail!("请先确认 Codex 任务已结束和共享接入变更"),
    }
}

impl Reviews {
    fn selection_digest(&self, key: [u8; 32]) -> Result<Option<[u8; 32]>> {
        Ok(self
            .journal
            .codex_selection(key)?
            .map(|bytes| Sha256::digest(&*bytes).into()))
    }

    fn offline(
        &self,
        profiles: &ClientProfiles,
        entry: &str,
        home: &Path,
        receipts: &bridge_storage::Journal,
    ) -> Result<()> {
        #[cfg(test)]
        let stopped = (self.codex_stopped)();
        #[cfg(not(test))]
        let stopped = bridge_platform::codex_processes_stopped();
        ensure!(stopped.context(STOPPED)?, STOPPED);
        let control = home.join("app-server-control");
        if let Some(metadata) = super::directory_metadata(&control)? {
            ensure!(metadata.is_dir() && !super::is_reparse(&metadata), STOPPED);
            ensure!(
                super::directory_metadata(&control.join("app-server-control.sock"))?.is_none(),
                STOPPED
            );
        }
        self.check_management(profiles, entry, receipts)
    }

    fn check_management(
        &self,
        profiles: &ClientProfiles,
        entry: &str,
        receipts: &bridge_storage::Journal,
    ) -> Result<()> {
        ensure!(!receipts.has_pending_codex_writes()?, PENDING);
        if entry == "desktop"
            && let Some(legacy) = profiles.legacy.as_ref()
        {
            ensure!(
                read_legacy_account_management(&legacy.join("accounts"))?
                    == LegacyAccountManagement::Auto,
                MANAGED
            );
        }
        Ok(())
    }

    pub(in crate::desktop) fn codex_summary(
        &self,
        profiles: &ClientProfiles,
        entry: &str,
        key: [u8; 32],
        receipts: &bridge_storage::Journal,
        choices: Choices,
        value: &mut Value,
    ) {
        value["nativeCodexFiles"] = json!(true);
        if let Err(error) = self.review_codex(profiles, entry, key, receipts, choices, value) {
            let message = match error.to_string().as_str() {
                STOPPED => STOPPED,
                UNKNOWN => UNKNOWN,
                PENDING => PENDING,
                bridge_platform::CODEX_DESKTOP_QUIT_PENDING => {
                    bridge_platform::CODEX_DESKTOP_QUIT_PENDING
                }
                _ => MANAGED,
            };
            value["nativeSwitchBlocker"] = json!(message);
        }
    }

    fn review_codex(
        &self,
        profiles: &ClientProfiles,
        entry: &str,
        key: [u8; 32],
        receipts: &bridge_storage::Journal,
        mut choices: Choices,
        value: &mut Value,
    ) -> Result<()> {
        let pending = self.pending()?;
        let selection = self.selection_digest(key)?;
        let rows = value["accounts"].as_array_mut().context(CHANGED)?;
        if pending.is_none()
            && selection.is_none()
            && choices.rows.is_empty()
            && !rows.iter().any(|row| row["apiArchive"] == true)
        {
            return Ok(());
        }
        let dir = profiles.account_home(entry)?;
        let home = Path::new(&dir.canonical_path);
        bridge_platform::check_codex_desktop_quit(home)?;
        let live = entry == "desktop" && bridge_codex::LocalRuntime::supports_live_session(home);
        if live {
            self.check_management(profiles, entry, receipts)?;
        } else {
            self.offline(profiles, entry, home, receipts)?;
            ensure!(
                value["activeId"].is_null() && value["current"]["status"] == "unknown",
                STOPPED
            );
        }
        let _pin = super::pin_directory(&dir)?;
        let snapshot = Snapshot::read(home)?;
        let active = Selection::read(&self.journal, key)?;
        let live = if live {
            Some(Box::new(live::Review::inspect(
                self,
                home,
                active.as_ref(),
                &snapshot,
                pending.is_some(),
            )?))
        } else {
            None
        };
        if let Some(receipt) = pending.as_ref() {
            transaction::restore_image(
                &self.journal,
                key,
                receipt,
                &snapshot.stamp,
                live.as_deref(),
            )?;
        } else {
            let baseline = if let Some(active) = &active {
                ensure!(active.applied == snapshot.stamp.hashes, CHANGED);
                &active.original
            } else {
                snapshot.image.native()?;
                &snapshot.image
            };
            let rows = value["accounts"].as_array_mut().context(CHANGED)?;
            let mut ids = std::collections::HashSet::new();
            for row in rows.iter() {
                ensure!(ids.insert(row["id"].as_str().context(CHANGED)?), CHANGED);
            }
            if let Some(active) = &active {
                ensure!(!ids.contains(active.native_id.as_str()), CHANGED);
            }
            choices.authorize(rows, baseline)?;
            if let Some(active) = &active
                && live.as_ref().is_none_or(|runtime| runtime.can_drain)
            {
                rows.push(json!({"id":active.native_id,"kind":"native","name":"原生接入","readOnly":true,"nativeAccount":true}));
            }
            if let Some(runtime) = &live {
                runtime.mark_targets(rows, &choices, active.as_ref())?;
            } else if let Some(active) = &active
                && active.saved == choices.rows.get(&active.active_id).copied()
            {
                value["activeId"] = json!(active.active_id);
            }
        }
        ensure!(
            self.selection_digest(key)? == selection && scope(profiles, entry)? == key,
            CHANGED
        );
        let review = Review {
            stamp: snapshot.stamp,
            selection,
            saved: choices,
            live,
        };
        let running = review.live.is_some();
        let ticket = self.issue(
            key,
            value["apiArchiveRevision"].as_str().context(CHANGED)?,
            pending.as_ref().map(|p| p.request_id()),
            Source::Codex(review),
        )?;
        value["nativeRequestId"] = json!(ticket);
        if running {
            value["nativeLiveApi"] = json!(true);
        }
        if pending.is_some() {
            value["switch"] = json!({"phase":"interrupted","operation":"codexFiles"});
        }
        Ok(())
    }
}

pub(in crate::desktop) fn protected_id(change: &ApiArchiveChange) -> Option<String> {
    match change {
        ApiArchiveChange::AddApi { id, .. } => id.clone(),
        ApiArchiveChange::Delete { id } => Some(id.clone()),
        _ => None,
    }
}

pub(in crate::desktop) fn protect_archive(
    directory: &bridge_storage::Directory,
    key: [u8; 32],
    id: Option<&str>,
) -> Result<()> {
    let journal = Journal::open(directory)?;
    ensure!(!journal.has_unresolved()?, UNKNOWN);
    if let Some(id) = id
        && let Some(active) = Selection::read(&journal, key)?
    {
        ensure!(id != active.active_id, "请先切换到其他接入");
    }
    Ok(())
}

impl Console {
    pub(in crate::desktop) async fn codex_select(
        &self,
        entry: String,
        revision: String,
        request: Value,
    ) -> Result<Value> {
        let (action, drain_confirmed) = parse(request)?;
        let guard = self.acquire_write_gate().await;
        ensure!(self.live_sessions.read().await.is_empty(), STOPPED);
        let profiles = self.local_profiles();
        let reviews = self.native_accounts.clone();
        let receipts = self.receipts.clone();
        let target = entry.clone();
        tokio::task::spawn_blocking(move || {
            let _write = guard;
            let _writer = profiles.directory.lock()?;
            let key = scope(&profiles, &target)?;
            let (source, request) = reviews.consume(key, &revision, &action)?;
            let Source::Codex(review) = source else {
                bail!(CHANGED)
            };
            let tx = transaction::Guard::open(
                &reviews, &profiles, &target, &receipts, key, &revision, &review,
            )?;
            tx.apply(request, action.kind, &review, drain_confirmed)
        })
        .await??;
        self.account_list_snapshot(json!({"entry":entry,"action":"list"}))
            .await
            .context("接入操作已处理，请刷新列表核对结果")
    }
}
