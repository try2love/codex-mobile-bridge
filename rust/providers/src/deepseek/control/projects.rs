use super::{CHANGED, ControlState, INVALID, Verified};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Debug, PartialEq)]
pub struct WorkspaceMembership {
    pub owner: [u8; 32],
    pub project_id: Option<String>,
    pub choices: Vec<(String, String)>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= 200 && !id.chars().any(char::is_control)
}

impl ControlState {
    pub fn can_organize(&self) -> bool {
        self.ready && self.idle && self.capabilities["organization"] == true
    }

    fn membership(&self, result: &Value) -> Result<WorkspaceMembership> {
        ensure!(
            result["scope"] == "native"
                && result["identity"]["id"] == self.sid
                && result["identity"]["cwd"] == self.summary["cwd"]
                && result.get("projectId") == self.summary.get("projectId"),
            CHANGED
        );
        let current = match result.get("projectId") {
            Some(Value::Null) => None,
            Some(Value::String(id)) if valid_id(id) => Some(id.clone()),
            _ => anyhow::bail!(INVALID),
        };
        let rows = result["projects"].as_array().context(INVALID)?;
        let mut seen = HashSet::new();
        let mut choices = Vec::new();
        for row in rows {
            let id = row["id"].as_str().context(INVALID)?;
            let title = row["title"].as_str().context(INVALID)?;
            ensure!(
                valid_id(id) && seen.insert(id) && !title.is_empty() && title.len() <= 32768,
                INVALID
            );
            choices.push((id.to_owned(), title.to_owned()));
        }
        ensure!(
            current.as_ref().is_none_or(|id| seen.contains(id.as_str())),
            CHANGED
        );
        Ok(WorkspaceMembership {
            owner: self.project_owner,
            project_id: current,
            choices,
        })
    }

    pub async fn projects(&self, plugin: &Verified) -> Result<WorkspaceMembership> {
        ensure!(self.can_organize(), CHANGED);
        let reader = plugin.connect().await?;
        let result = reader
            .membership(&self.sid, json!({"operation":"read"}))
            .await?;
        self.membership(&result)
    }

    /// None means the plugin explicitly rejected the change before writing.
    /// Once handed to Harness, a missing or inconsistent reply remains unknown.
    pub async fn set_project(
        &self,
        plugin: &Verified,
        target: Option<&str>,
        authorize: impl FnOnce() -> bool,
    ) -> Result<Option<WorkspaceMembership>> {
        let Ok(reader) = plugin.connect().await else {
            return Ok(None);
        };
        let Ok(current) = plugin.observe(&reader, &self.public_id).await else {
            return Ok(None);
        };
        if !current.can_organize() || current.version != self.version || !authorize() {
            return Ok(None);
        }
        let reply = reader.membership(&self.sid, json!({
            "operation":"set-project", "projectId":target,
            "expectedProjectId":self.summary["projectId"], "expectedDirectory":self.directory,
        })).await?;
        if reply["notSent"] == true {
            return Ok(None);
        }
        ensure!(
            reply["status"] == "confirmed" && reply["projectId"] == json!(target),
            CHANGED
        );
        let after = plugin.observe(&reader, &self.public_id).await?;
        ensure!(
            after.project_owner == self.project_owner && after.can_organize(),
            CHANGED
        );
        let membership = after.membership(&reply)?;
        let reread = reader
            .membership(&self.sid, json!({"operation":"read"}))
            .await?;
        ensure!(after.membership(&reread)? == membership, CHANGED);
        Ok(Some(membership))
    }
}
