//! The native catalog is dynamic. Bind a choice to its effective sandbox and
//! approval policy as well as the session observed when the dialog opened.
use super::{CHANGED, Command, ControlState, INVALID, Reader, Verified, digest};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PermissionCatalog {
    mode: String,
    access_revision: String,
    options: Vec<Preset>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Preset {
    value: String,
    name: String,
    description: Option<String>,
    sandbox: String,
    approval: String,
    requires_confirmation: bool,
}

fn valid(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= 256
        && !value.chars().any(char::is_control)
}

pub(super) fn selection(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| valid(value))
}

impl PermissionCatalog {
    fn revision(&self, state: &ControlState) -> Result<String> {
        ensure!(
            self.mode == state.permission
                && (1..=64).contains(&self.options.len())
                && self.access_revision.len() == 64
                && self.access_revision.bytes().all(|c| c.is_ascii_hexdigit()),
            CHANGED
        );
        let mut seen = HashSet::new();
        for item in &self.options {
            ensure!(
                valid(&item.value)
                    && item.value != "custom"
                    && seen.insert(&item.value)
                    && valid(&item.name)
                    && item.description.as_ref().is_none_or(
                        |text| text.len() <= 2048 && !text.chars().any(char::is_control)
                    )
                    && matches!(
                        item.sandbox.as_str(),
                        "read-only" | "workspace-write" | "danger-full-access"
                    )
                    && matches!(item.approval.as_str(), "ask" | "never")
                    && item.requires_confirmation
                        == (item.sandbox == "danger-full-access" || item.approval == "never"),
                INVALID
            );
        }
        Ok(hex::encode(digest((
            state.version,
            &self.access_revision,
            &self.options,
        ))?))
    }
}

impl ControlState {
    pub(super) fn can_select_permission(&self) -> bool {
        self.ready && self.can_send && self.capabilities["permissions"] == true
    }

    pub fn project_permissions(&self, meta: &mut Value) {
        meta["permissionMode"] = json!(self.permission);
        meta["permissionLabel"] = json!(self.permission_label.as_ref().unwrap_or(&self.permission));
        meta["capabilities"]["permissions"] = json!(self.can_select_permission());
    }

    pub async fn permissions(&self, plugin: &Verified) -> Result<Value> {
        ensure!(self.can_select_permission(), CHANGED);
        let reader = plugin.connect().await?;
        let catalog = reader.permissions(&self.sid).await?;
        let revision = catalog.revision(self)?;
        ensure!(
            plugin.observe(&reader, &self.public_id).await?.version == self.version,
            CHANGED
        );
        Ok(
            json!({"title":"权限", "mode":catalog.mode, "options":catalog.options, "accessRevision":revision}),
        )
    }

    pub(super) async fn permission_command(
        &self,
        reader: &Reader<'_>,
        mode: String,
        revision: String,
        confirmed: bool,
    ) -> Result<Command> {
        let catalog = reader.permissions(&self.sid).await?;
        ensure!(
            catalog.revision(self)? == revision
                && catalog
                    .options
                    .iter()
                    .any(|item| { item.value == mode && item.requires_confirmation == confirmed }),
            CHANGED
        );
        Ok(Command {
            action: "access",
            body: json!({"mode":mode,"accessRevision":catalog.access_revision,"confirmed":confirmed}),
        })
    }

    pub fn confirms_permission(&self, before: &Self, mode: &str) -> bool {
        self.can_select_permission()
            && self.source == before.source
            && self.summary["model"] == before.summary["model"]
            && self.summary["effort"] == before.summary["effort"]
            && self.turn == before.turn
            && self.permission == mode
    }
}
