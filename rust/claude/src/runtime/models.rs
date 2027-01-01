use super::{ClaudeCliRuntime, ClaudeModelCatalog, ControlRequest, sanitize_model_catalog};
use anyhow::{Context, Result, ensure};
use bridge_domain::CreationSelection;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use uuid::Uuid;

#[derive(Clone, Serialize)]
pub struct ClaudeAppliedSettings {
    pub model: String,
    pub effort: Option<String>,
}

// The UI selects resolved IDs. Only the originating CLI can supply the
// corresponding set_model values, including the special default choice.
#[derive(Serialize)]
pub struct ClaudeSessionModels {
    pub catalog: ClaudeModelCatalog,
    pub applied: ClaudeAppliedSettings,
    owner: Uuid,
    aliases: BTreeMap<String, String>,
}

fn applied(settings: &Value) -> Result<ClaudeAppliedSettings> {
    let state = &settings["applied"];
    let model = state["model"]
        .as_str()
        .filter(|model| crate::valid_model_text(model, 256))
        .context("Claude 未报告当前模型")?;
    let effort = match &state["effort"] {
        Value::Null => None,
        value => Some(
            value
                .as_str()
                .filter(|effort| crate::valid_model_text(effort, 64))
                .context("Claude 思考强度无效")?
                .to_owned(),
        ),
    };
    Ok(ClaudeAppliedSettings {
        model: model.to_owned(),
        effort,
    })
}

pub(super) fn confirms_effort(settings: &Value, level: &str) -> bool {
    if level != "auto" {
        return settings["applied"]["effort"] == level;
    }
    // With the override cleared, applied.effort can still be the model default.
    settings["sources"].as_array().is_some_and(|sources| {
        sources.iter().all(|source| {
            source["source"].is_string()
                && (source["source"] != "flagSettings"
                    || (source["settings"].is_object()
                        && source["settings"]["effortLevel"].is_null()))
        })
    })
}

impl ClaudeSessionModels {
    /// Keep the raw CLI aliases on the machine that owns the process. A choice
    /// is valid only for the same history, executable, owner and applied settings.
    pub fn identity(&self, session: Uuid, profile: &str, guard: &str) -> Result<String> {
        let binding =
            serde_json::to_vec(&("claude-session-models", session, profile, guard, self))?;
        Ok(format!("{:x}", Sha256::digest(binding)))
    }

    fn resolve<'a>(&'a self, model: &'a str, manual: bool) -> Result<(&'a str, &'a str)> {
        if model != "default"
            && let Some((alias, resolved)) = self
                .aliases
                .iter()
                .find(|(alias, resolved)| *alias != "default" && *resolved == model)
        {
            return Ok((alias, resolved));
        }
        ensure!(manual || model == "default", "模型已离开 Claude 目录");
        if let Some(resolved) = self.aliases.get(model) {
            return Ok((model, resolved));
        }
        ensure!(manual && model != "default", "Claude 未确认默认模型");
        Ok((model, model))
    }
}

impl ClaudeCliRuntime {
    async fn read_settings(&self) -> Result<Value> {
        self.control(self.owner_generation, Uuid::new_v4(), ControlRequest::Read)
            .await
    }

    pub async fn session_models(&self, operation: Uuid) -> Result<ClaudeSessionModels> {
        let owner = self.owner_generation;
        let raw = self.list_models(owner, operation).await?;
        let catalog = sanitize_model_catalog(&raw)?;
        let mut aliases = BTreeMap::new();
        for row in raw["models"].as_array().context("Claude 模型目录无效")? {
            let alias = row["value"].as_str().context("缺少模型别名")?;
            let resolved = row["resolvedModel"].as_str().context("缺少模型标识")?;
            ensure!(
                aliases
                    .insert(alias.to_owned(), resolved.to_owned())
                    .is_none(),
                "Claude 模型别名冲突"
            );
        }
        let applied = applied(&self.read_settings().await?)?;
        self.settings_unconfirmed.store(false, Ordering::Release);
        Ok(ClaudeSessionModels {
            catalog,
            applied,
            owner,
            aliases,
        })
    }

    /// The host serializes writes and reserves the operation before this first
    /// mutation. A missing acknowledgement or a partial update is never retried.
    pub async fn change_model(
        &self,
        operation: Uuid,
        source: &ClaudeSessionModels,
        choice: &CreationSelection,
    ) -> Result<ClaudeAppliedSettings> {
        let (value, expected) = source.resolve(&choice.model, choice.manual_model)?;
        self.settings_unconfirmed.store(true, Ordering::Release);
        let result = self
            .control(
                source.owner,
                operation,
                ControlRequest::Set(value.to_owned()),
            )
            .await?;
        ensure!(result["model"] == expected, "Claude 未确认所选模型");
        if let Some(level) = &choice.effort {
            let flag = (level != "auto").then(|| level.clone());
            self.control(source.owner, Uuid::new_v4(), ControlRequest::Effort(flag))
                .await?;
        }
        let settings = self.read_settings().await?;
        let current = applied(&settings)?;
        ensure!(
            current.model == expected
                && choice
                    .effort
                    .as_deref()
                    .is_none_or(|level| confirms_effort(&settings, level)),
            "Claude 模型或思考强度未生效"
        );
        self.settings_unconfirmed.store(false, Ordering::Release);
        Ok(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn auto_removes_the_override_even_when_the_default_is_medium() {
        let mut settings = json!({"applied":{"effort":"medium"}});
        assert!(!confirms_effort(&settings, "auto"));
        settings["sources"] =
            json!([{"source":"flagSettings","settings":{"effortLevel":"medium"}}]);
        assert!(!confirms_effort(&settings, "auto"));
        assert!(!confirms_effort(&settings, "high"));
        settings["sources"] = json!([]);
        assert!(confirms_effort(&settings, "auto"));
    }
}
