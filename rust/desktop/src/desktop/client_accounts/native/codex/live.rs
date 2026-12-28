//! Listing binds the managed process but never loads
//! a token from its cache. Only the confirmed transaction can check that cache.
use super::{
    CHANGED, Choices, Reviews, STOPPED, Selection, Snapshot,
    files::{CONFIG, Image, Login},
    saved::Binding,
};
use anyhow::{Context, Result, ensure};
use bridge_codex::{
    LocalRuntime,
    accounts::{ApiRoute, LiveRoute, supports_drain},
};
use bridge_platform::CodexSocketOwner;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) struct Review {
    pub owner: CodexSocketOwner,
    pub route: LiveRoute,
    pub can_drain: bool,
}

impl Review {
    pub fn inspect(
        reviews: &Reviews,
        home: &Path,
        active: Option<&Selection>,
        snapshot: &Snapshot,
        recovery: bool,
    ) -> Result<Self> {
        let owner = LocalRuntime::discover(home)?
            .managed_daemon()
            .context(STOPPED)?;
        let route = match active {
            Some(active) => {
                let config = snapshot.image.get(CONFIG).context(CHANGED)?;
                ensure!(recovery || active.applied == snapshot.stamp.hashes, CHANGED);
                if matches!(active.saved, Some(Binding::ChatGpt(_))) {
                    ensure!(
                        active.original.native()?.chatgpt_config()? == config,
                        STOPPED
                    );
                    LiveRoute::SavedChatGpt
                } else {
                    LiveRoute::Api(
                        ApiRoute::checked(active.original.native()?, config).context(STOPPED)?,
                    )
                }
            }
            None => LiveRoute::Native,
        };
        let can_drain = supports_drain(home, &owner);
        ensure!(route.api().is_some() || can_drain, STOPPED);
        let review = Self {
            owner,
            route,
            can_drain,
        };
        review.login(&snapshot.image)?;
        review.check(reviews, home, None)?;
        Ok(review)
    }

    pub fn login(&self, image: &Image) -> Result<Login> {
        match self.route {
            LiveRoute::Api(_) => image.api_key().map(Login::ApiKey),
            LiveRoute::SavedChatGpt => image.chatgpt_access().map(Login::ChatGpt),
            LiveRoute::Native => image.native_login(),
        }
    }

    pub fn generation(&self) -> Result<[u8; 32]> {
        Ok(Sha256::digest(serde_json::to_vec(&(
            self.owner.pid,
            &self.owner.creation_token,
            &self.owner.image,
            &self.owner.user_identity,
        ))?)
        .into())
    }

    pub fn check(&self, _reviews: &Reviews, home: &Path, proxy: Option<u32>) -> Result<()> {
        let current = LocalRuntime::discover(home)?
            .managed_daemon()
            .context(STOPPED)?;
        ensure!(current == self.owner, CHANGED);
        #[cfg(test)]
        let check = _reviews.other_codex_stopped;
        #[cfg(not(test))]
        let check = bridge_platform::other_codex_processes_stopped;
        ensure!(
            check(&[self.owner.pid, proxy.unwrap_or(0)]).context(STOPPED)?,
            STOPPED
        );
        Ok(())
    }

    pub fn mark_targets(
        &self,
        rows: &mut [Value],
        choices: &Choices,
        active: Option<&Selection>,
    ) -> Result<()> {
        for row in rows {
            let id = row["id"].as_str().context(CHANGED)?;
            if row["apiArchive"] != true
                && row["savedSelectable"] != true
                && row["nativeAccount"] != true
            {
                continue;
            }
            let same_route = self.route.api().is_some_and(|route| {
                if row["apiArchive"] == true {
                    row["baseUrl"] == route.base_url && row["model"] == route.model
                } else {
                    choices
                        .routes
                        .get(id)
                        .is_some_and(|(url, model)| url == &route.base_url && model == &route.model)
                }
            });
            if active.is_some_and(|active| {
                active.active_id == id && active.saved == choices.rows.get(id).copied()
            }) {
                row["nativeSelected"] = json!(true);
            } else if same_route && row["kind"] == "api" {
                row["nativeLiveTarget"] = json!(true);
            } else if self.can_drain {
                row["nativeDrainTarget"] = json!(true);
            }
        }
        Ok(())
    }
}
