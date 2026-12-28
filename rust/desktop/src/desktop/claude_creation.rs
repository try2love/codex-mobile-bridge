use super::{ClaudeCliRuntime, ClaudeCliStore, Console};
use anyhow::{Context, Result, ensure};
use bridge_app::normalization::validate_claude_creation_model;
use bridge_domain::CreationSelection;
use bridge_providers::{ClaudeCreateTarget, ClaudeLaunchModel, ClaudeModelCatalog};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::task::spawn_blocking;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Choice {
    Selected(CreationSelection),
    Native {},
}

impl Choice {
    pub(super) fn bind(&self, original: [u8; 32]) -> Result<[u8; 32]> {
        let Self::Selected(selection) = self else {
            return Ok(original);
        };
        // Catalog freshness must not turn a replay into a different request.
        let intent = serde_json::to_vec(&(
            "claude-create-model-v1",
            original,
            &selection.model,
            &selection.effort,
            selection.manual_model,
            selection.manual_effort,
        ))?;
        Ok(Sha256::digest(intent).into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelsRequest {
    cwd: String,
}

pub(super) fn validate_cwd(cwd: &str) -> Result<()> {
    ensure!(
        !cwd.trim().is_empty()
            && cwd.len() <= 32_768
            && !cwd.chars().any(char::is_control)
            && Path::new(cwd).is_absolute(),
        "Claude 项目目录必须是有效的本机绝对路径"
    );
    Ok(())
}

struct Catalog {
    scope: [u8; 32],
    identity: String,
    source: Option<ClaudeModelCatalog>,
}

impl Catalog {
    fn validate(self, selection: CreationSelection) -> Result<ClaudeLaunchModel> {
        validate_claude_creation_model(&selection, self.identity, self.source)?;
        Ok(ClaudeLaunchModel::from_selection(selection, self.scope))
    }
}

impl Console {
    async fn claude_creation_catalog(&self, target: &ClaudeCreateTarget) -> Result<Catalog> {
        let target = target.clone();
        let scope = spawn_blocking(move || target.model_scope()).await??;
        let owners: Vec<_> = self
            .claude_live_sessions
            .read()
            .await
            .values()
            .cloned()
            .collect();
        let mut source = None;
        for owner in owners {
            let Ok(runtime) = owner.runtime.try_lock() else {
                continue;
            };
            if let Some(catalog) = runtime.creation_catalog(&scope) {
                ensure!(
                    source.as_ref().is_none_or(|existing| existing == catalog),
                    "Claude 当前项目的模型目录不一致，请重新核对会话"
                );
                source = Some(catalog.clone());
            }
        }
        let binding = serde_json::to_vec(&(
            "claude-creation-v1",
            self.history_cursor_key,
            scope,
            &source,
        ))?;
        Ok(Catalog {
            scope,
            identity: hex::encode(Sha256::digest(binding)),
            source,
        })
    }

    pub(super) async fn claude_creation_models(&self, value: Value) -> Result<Value> {
        let input: ModelsRequest =
            serde_json::from_value(value).context("Claude 新建模型请求无效")?;
        validate_cwd(&input.cwd)?;
        let _slot = self
            .status_reads
            .try_acquire()
            .context("请稍后再读取模型目录")?;
        let target = spawn_blocking(move || {
            ClaudeCliStore::from_environment()
                .prepare_create_target(Uuid::new_v4(), Path::new(&input.cwd))
        })
        .await??;
        let catalog = self.claude_creation_catalog(&target).await?;
        let state = if catalog.source.is_some() {
            "cached"
        } else {
            "unavailable"
        };
        let mut result = match catalog.source {
            Some(source) => serde_json::to_value(source)?,
            None => json!({"models":[],"capabilities":{"models":false,"manualModels":true,
                "manualEffort":true,"effort":false}}),
        };
        result["cache"] = json!({"identity":catalog.identity,"state":state});
        Ok(result)
    }

    pub(super) async fn prepare_claude_creation(
        &self,
        store: &ClaudeCliStore,
        target: &ClaudeCreateTarget,
        choice: Choice,
    ) -> Result<ClaudeCliRuntime> {
        let selection = match choice {
            Choice::Native {} => None,
            Choice::Selected(input) => Some(
                self.claude_creation_catalog(target)
                    .await?
                    .validate(input)?,
            ),
        };
        store.launch_verified_creation(target, selection).await
    }
}
