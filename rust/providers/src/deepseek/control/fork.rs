use super::{CHANGED, ControlState, INVALID, MAX_SEQUENCE, Verified, digest};
use crate::deepseek::history_proof;
use anyhow::{Context, Result, ensure};
use hmac::Mac;
use std::collections::HashSet;
use uuid::Uuid;

pub struct Fork<'a> {
    parent: &'a ControlState,
    plugin: &'a Verified,
    sequence: u64,
    pub target: [u8; 32],
}

impl ControlState {
    pub(super) fn can_fork(&self) -> bool {
        self.ready && self.idle && self.turn.is_some() && self.capabilities["fork"] == true
    }

    pub fn fork<'a>(
        &'a self,
        plugin: &'a Verified,
        generation: Uuid,
        point: &str,
    ) -> Result<Fork<'a>> {
        ensure!(self.can_fork(), CHANGED);
        let (raw, tag) = point.split_once('.').context(INVALID)?;
        let sequence = raw.parse::<u64>()?;
        ensure!(
            raw == sequence.to_string() && sequence <= MAX_SEQUENCE && tag.len() == 64,
            INVALID
        );
        let scope = serde_json::to_vec(&(plugin.generation(), &self.summary))?;
        history_proof(generation, &scope, &format!("fork:{sequence}"))?
            .verify_slice(&hex::decode(tag)?)
            .context(CHANGED)?;
        // The same stored cut remains reserved across logins and plugin reloads.
        let target = digest((
            "harness-fork",
            plugin.pinned.instance_id,
            &self.public_id,
            &self.directory,
            sequence,
        ))?;
        Ok(Fork {
            parent: self,
            plugin,
            sequence,
            target,
        })
    }
}

impl Fork<'_> {
    /// None is a failed preflight. Even a native error can leave a stored child
    /// behind, so failures after dispatch are always uncertain.
    pub async fn dispatch(&self, authorized: impl Fn() -> bool) -> Result<Option<Uuid>> {
        let parent = self.parent;
        let Ok(reader) = self.plugin.connect().await else {
            return Ok(None);
        };
        let Ok(existing) = reader.sessions().await else {
            return Ok(None);
        };
        let existing: HashSet<_> = existing.into_iter().map(|row| row.id).collect();
        let Ok(before) = self.plugin.observe(&reader, &parent.public_id).await else {
            return Ok(None);
        };
        if before.version != parent.version || !before.can_fork() || !authorized() {
            return Ok(None);
        }
        let id = reader.fork(&parent.sid, self.sequence).await?;
        ensure!(
            authorized() && id != parent.sid && !existing.contains(&id),
            CHANGED
        );
        let child = reader
            .sessions()
            .await?
            .into_iter()
            .find(|row| row.id == id)
            .context(CHANGED)?;
        // Windows may spell the same profile directory with an 8.3 alias.
        // Verify both the resolved path and the directory object on both sides.
        let (path, directory) = child.project()?;
        ensure!(
            path == parent.project
                && directory == parent.directory
                && serde_json::json!(child.project_id) == parent.summary["projectId"],
            CHANGED
        );
        let (account, _) = reader.active_models(Some(&id)).await?;
        let provider = account["activeId"].as_str().context(CHANGED)?;
        ensure!(
            account["modelCatalogIdentity"] == parent.account_identity
                && child
                    .model
                    .as_deref()
                    .and_then(|m| m.split_once('/'))
                    .is_some_and(|(p, _)| p == provider)
                && self.plugin.observe(&reader, &parent.public_id).await?.owner == parent.owner
                && authorized(),
            CHANGED
        );
        Ok(Some(child.public_uuid(self.plugin.pinned.instance_id)))
    }
}
