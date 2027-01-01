//! The new-chat picker and thread/start must agree on the same native owner.
use super::{CatalogRequests, CatalogScope, read_active_catalog_config, valid_model_id};
use crate::{ConnectedRuntime, LocalRuntime, api_catalog, index};
use anyhow::{Context, Result, ensure};
use bridge_domain::{CreationSelection as Selection, ModelCatalog};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::OnceLock, time::Duration};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Choice {
    Selected(Selection),
    Native {},
}

// Keep the existing receipt bytes (including null effort). A refreshed catalog
// identity is a precondition, never a new intent.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelIntent<'a> {
    model: &'a str,
    effort: Option<&'a str>,
    manual_model: bool,
    manual_effort: bool,
}

impl Choice {
    pub fn selection(&self) -> Option<&Selection> {
        match self {
            Self::Selected(value) => Some(value),
            Self::Native {} => None,
        }
    }

    pub fn bind_intent(&self, original: [u8; 32]) -> [u8; 32] {
        let Some(selection) = self.selection() else {
            return original;
        };
        let mut hash = Sha256::new();
        hash.update(b"codex-create-model-v1\0");
        hash.update(original);
        hash.update(
            serde_json::to_vec(&ModelIntent {
                model: &selection.model,
                effort: selection.effort.as_deref(),
                manual_model: selection.manual_model,
                manual_effort: selection.manual_effort,
            })
            .expect("model intent contains only strings and flags"),
        );
        hash.finalize().into()
    }
}

pub struct CreationCatalog {
    pub catalog: ModelCatalog,
    pub identity: String,
    pub provider: String,
}

impl CreationCatalog {
    pub fn project(&self) -> Value {
        let mut value = json!(self.catalog);
        value["cache"] = json!({"identity":self.identity, "state":"fresh"});
        value["capabilities"] = json!({"models":true,"manualModels":true,"manualEffort":true});
        value
    }
}

impl CreationCatalog {
    pub fn apply(&self, selection: &Selection, params: &mut Value) -> Result<()> {
        ensure!(
            selection.model_catalog_identity == self.identity && !self.identity.is_empty(),
            "账号、项目或模型目录已变化，请刷新并重新选择"
        );
        ensure!(
            valid_model_id(&selection.model) && selection.model != "__manual__",
            "模型名称无效"
        );
        let row = self
            .catalog
            .models
            .iter()
            .find(|row| row.id == selection.model);
        ensure!(
            row.is_some() || selection.manual_model,
            "当前目录没有所选模型"
        );
        if let Some(effort) = &selection.effort {
            ensure!(super::valid_effort(effort), "无效的思考强度");
            ensure!(
                selection.manual_effort || row.is_some_and(|m| m.efforts.contains(effort)),
                "当前模型不支持所选思考强度"
            );
            params["config"] = json!({"model_reasoning_effort":effort});
        } else {
            ensure!(
                !selection.manual_effort && row.is_none_or(|m| m.efforts.is_empty()),
                "请选择思考强度"
            );
        }
        params["model"] = json!(selection.model);
        Ok(())
    }
}

pub fn verify_start(
    selection: &Selection,
    result: &Value,
    provider: &str,
    cwd: &Path,
) -> Result<()> {
    ensure!(
        result["model"].as_str() == Some(selection.model.as_str())
            && crate::creation::confirmed_provider(result, cwd)? == provider
            && selection
                .effort
                .as_deref()
                .is_none_or(|effort| result["reasoningEffort"].as_str() == Some(effort)),
        "Codex 未确认所选模型、来源或思考强度"
    );
    Ok(())
}

pub async fn read(
    runtime: &LocalRuntime,
    connection: &ConnectedRuntime,
    scope: &str,
    cwd: Option<&Path>,
) -> Result<CreationCatalog> {
    static KEY: OnceLock<Uuid> = OnceLock::new();
    read_with_key(
        runtime,
        connection,
        scope,
        cwd,
        KEY.get_or_init(Uuid::new_v4).as_bytes(),
    )
    .await
}

// Short-lived helpers use a private, target-local key across invocations.
pub async fn read_with_key(
    runtime: &LocalRuntime,
    connection: &ConnectedRuntime,
    scope: &str,
    cwd: Option<&Path>,
    key: &[u8],
) -> Result<CreationCatalog> {
    tokio::time::timeout(
        Duration::from_secs(60),
        read_verified(runtime, connection, scope, cwd, key),
    )
    .await
    .context("新建会话模型目录读取超时")?
}

async fn read_verified(
    runtime: &LocalRuntime,
    connection: &ConnectedRuntime,
    scope: &str,
    cwd: Option<&Path>,
    key: &[u8],
) -> Result<CreationCatalog> {
    let owner = connection
        .owner
        .as_ref()
        .context("无法核验 Codex 进程身份")?;
    let client = &connection.client;
    runtime.verify_owner(client, owner).await?;
    let target = match cwd {
        Some(cwd) => CatalogScope::Session { cwd, provider: "" },
        None => CatalogScope::Account,
    };
    let active = read_active_catalog_config(client, target).await?;
    let account =
        || CatalogRequests::request(client, "account/read", json!({"refreshToken":false}));
    let auth_digest = || {
        api_catalog::read_auth_snapshot(runtime.home())
            .map(|snapshot| snapshot.digest)
            .map_err(anyhow::Error::msg)
    };
    let before = account().await?;
    let auth = auth_digest()?;
    let (catalog, environment) = index::read_prepared_catalog(runtime, connection, &active).await?;
    ensure!(
        active.environment_names().is_empty() || environment.is_some(),
        "无法核验 Codex 认证环境"
    );
    ensure!(
        active.unchanged(client).await && account().await? == before && auth_digest()? == auth,
        "Codex 当前接入已变化，请刷新模型目录"
    );
    runtime.verify_owner(client, owner).await?;

    let mut mac = Hmac::<Sha256>::new_from_slice(key)?;
    mac.update(b"codex-creation-catalog-v1");
    mac.update(&serde_json::to_vec(&(
        scope,
        owner,
        &active.config,
        before,
        auth,
        environment,
        &catalog,
    ))?);
    Ok(CreationCatalog {
        catalog,
        provider: active.provider,
        identity: hex::encode(mac.finalize().into_bytes()),
    })
}
