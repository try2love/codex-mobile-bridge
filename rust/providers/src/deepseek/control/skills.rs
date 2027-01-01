//! Only the attached session's current user-invocable skills can be sent.
//! Provider metadata, installation paths and native error text stay local.
use super::{CHANGED, ControlState, INVALID, Verified};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillCatalog {
    native_skill_commands: bool,
    capabilities: Value,
    skills: Vec<Entry>,
    plugin_error: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    id: String,
    name: String,
    kind: String,
    selectable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
}

fn valid_name(name: &str) -> bool {
    name.len() <= 256
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

impl SkillCatalog {
    fn validate(&self, include_plugins: bool) -> Result<()> {
        ensure!(
            self.native_skill_commands && self.capabilities["skills"] == true,
            CHANGED
        );
        ensure!(self.skills.len() <= 4096, INVALID);
        let mut ids = HashSet::new();
        for entry in &self.skills {
            ensure!(
                !entry.id.trim().is_empty()
                    && entry.id.len() <= 512
                    && !entry.id.chars().any(char::is_control)
                    && ids.insert(&entry.id)
                    && entry.name.len() <= 512
                    && !entry.name.chars().any(char::is_control)
                    && entry.description.as_ref().is_none_or(|s| s.len() <= 16384)
                    && entry.status.as_ref().is_none_or(|s| s.len() <= 128),
                INVALID
            );
            match entry.kind.as_str() {
                "skill" => ensure!(
                    entry.id == entry.name && (!entry.selectable || valid_name(&entry.id)),
                    INVALID
                ),
                "plugin" => ensure!(
                    include_plugins && !entry.selectable && entry.id.starts_with("installed:"),
                    INVALID
                ),
                _ => anyhow::bail!(INVALID),
            }
        }
        Ok(())
    }

    pub(super) fn require(&self, selected: &[String]) -> Result<()> {
        self.validate(false)?;
        for id in selected {
            ensure!(
                self.skills.iter().any(|s| s.selectable && s.id == *id),
                CHANGED
            );
        }
        Ok(())
    }
}

impl ControlState {
    pub fn supports_skills(&self) -> bool {
        self.ready && self.capabilities["skills"] == true
    }

    pub(super) fn validate_skill_selection(&self, selected: &[String]) -> Result<()> {
        ensure!(selected.is_empty() || self.supports_skills(), CHANGED);
        let mut seen = HashSet::new();
        ensure!(
            selected.len() <= 8 && selected.iter().all(|id| valid_name(id) && seen.insert(id)),
            INVALID
        );
        Ok(())
    }

    pub async fn skills(
        &self,
        plugin: &Verified,
        include_plugins: bool,
        include_models: bool,
    ) -> Result<Value> {
        ensure!(self.supports_skills(), CHANGED);
        let reader = plugin.connect().await?;
        let catalog = reader.skills(&self.sid, include_plugins).await?;
        catalog.validate(include_plugins)?;
        ensure!(
            plugin.observe(&reader, &self.public_id).await?.version == self.version,
            CHANGED
        );
        let mut data = if include_models && self.can_choose_model {
            self.catalog()
        } else {
            json!({"capabilities":{}})
        };
        data["nativeSkillCommands"] = json!(true);
        data["capabilities"]["skills"] = json!(true);
        data["skills"] = serde_json::to_value(catalog.skills)?;
        if include_plugins && catalog.plugin_error.is_some() {
            data["pluginError"] = json!("当前 Harness 未提供插件清单，请更新或重新打开 Harness");
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_need_a_unique_invocable_entry_in_the_current_catalog() -> Result<()> {
        let entry = json!({"id":"review","name":"review","selectable":true,"kind":"skill","provider":"private"});
        let catalog = |skills: Value| {
            serde_json::from_value::<SkillCatalog>(json!({
                "nativeSkillCommands":true,"capabilities":{"skills":true},"skills":skills
            }))
        };
        let selected = ["review".to_owned()];
        let mut value = catalog(json!([entry]))?;
        value.require(&selected)?;
        assert!(!serde_json::to_string(&value.skills)?.contains("private"));
        value.native_skill_commands = false;
        assert!(value.require(&selected).is_err());
        assert!(catalog(json!([entry, entry]))?.require(&selected).is_err());
        let mut disabled = entry;
        disabled["selectable"] = json!(false);
        assert!(catalog(json!([disabled]))?.require(&selected).is_err());
        for invalid in [
            "",
            "review-",
            "a--b",
            "a/b",
            "review /extra",
            "installed:review",
        ] {
            assert!(!valid_name(invalid));
        }
        Ok(())
    }
}
