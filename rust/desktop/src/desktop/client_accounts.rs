//! API drafts from the original desktop client panel. Saving never selects an execution owner.
mod claude;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use claude::desktop_binding;
mod claude_cli;
#[cfg(windows)]
mod deepseek;
#[cfg(windows)]
pub(super) mod native;
#[cfg(test)]
mod tests;
use super::{ClientProfiles, Console};
use anyhow::{Context, Result, bail, ensure};
use bridge_model_catalog::{ApiCatalogRequest, fetch_models, valid_model_id};
use bridge_storage::{
    ApiArchive, ApiArchiveChange, ApiConnection, ApiDraft, ClientApiProtocol, ClientApiSettings,
    ClientFamily, DEEPSEEK_API_URL,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use tokio::task::spawn_blocking;
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Draft {
    id: Option<String>,
    base_url: Option<String>,
    api_key: Zeroizing<String>,
    auth_scheme: Option<String>,
}

impl Draft {
    fn resolve(self, family: ClientFamily) -> Result<(ApiDraft, ClientApiProtocol)> {
        let (base_url, protocol) = match family {
            ClientFamily::Deepseek => {
                ensure!(
                    self.base_url.is_none() && self.auth_scheme.is_none(),
                    "仅支持 DeepSeek 官方 API"
                );
                (DEEPSEEK_API_URL.to_owned(), ClientApiProtocol::Deepseek)
            }
            ClientFamily::Claude => {
                let scheme = match self.auth_scheme.as_deref() {
                    Some("bearer") => ClientApiProtocol::ClaudeBearer,
                    Some("x-api-key") => ClientApiProtocol::ClaudeKey,
                    _ => bail!("API 认证方式无效"),
                };
                (self.base_url.context("请填写完整的 API 地址")?, scheme)
            }
            ClientFamily::Codex => bail!("客户端类型无效"),
        };
        Ok((
            ApiDraft {
                id: self.id,
                base_url,
                api_key: self.api_key,
            },
            protocol,
        ))
    }
}

#[derive(Clone)]
struct Target {
    family: ClientFamily,
    entry: Option<String>,
}

impl Target {
    #[cfg(windows)]
    fn default_claude(&self) -> bool {
        self.family == ClientFamily::Claude && self.entry.as_deref().is_none_or(|id| id == "claude")
    }

    fn scope(&self, profiles: &ClientProfiles) -> Result<[u8; 32]> {
        if self.family == ClientFamily::Deepseek
            && self.entry.as_deref().is_none_or(|id| id == "deepseek")
        {
            super::dsh::require_native(&profiles.directory)?;
        }
        let identity = match self.entry.as_deref() {
            Some(entry) if entry != self.family.name() => {
                let selected = profiles.resolve(self.family, entry)?;
                Some((selected.id, selected.object_id))
            }
            _ => None,
        };
        let mut digest = Sha256::new();
        digest.update(b"codex-mobile-bridge:desktop-client-api:v1\0");
        digest.update(serde_json::to_vec(&(self.family, identity))?);
        Ok(digest.finalize().into())
    }
}

fn summary(family: ClientFamily, archive: ApiArchive) -> Value {
    let revision = archive.revision().to_owned();
    let accounts = archive
        .into_rows()
        .into_iter()
        .map(|row| {
            json!({
                "id":row.id, "kind":"api", "name":row.name, "saved":true,
                "canSwitch":false, "canReadQuota":false,
            })
        })
        .collect::<Vec<_>>();
    json!({"provider":family, "accounts":accounts, "apiArchiveRevision":revision,
        "activeId":null, "current":null, "canSwitch":false, "canImport":false,
        "canSyncLocalCli":false, "capabilities":{"quota":false,"addApi":true,
            "models":family==ClientFamily::Claude}})
}

fn editor(archive: ApiArchive, id: &str) -> Result<Value> {
    let row = archive
        .into_rows()
        .into_iter()
        .find(|row| row.id == id)
        .context("找不到此接入")?;
    let settings = row.client.context("API 档案类型不匹配")?;
    let mut value = json!({"id":row.id,"name":row.name,"kind":"api","api":{"hasKey":true}});
    if settings.protocol != ClientApiProtocol::Deepseek {
        value["api"]["baseUrl"] = json!(row.base_url);
        value["api"]["models"] = json!(settings.models);
        value["api"]["authScheme"] = json!(if settings.protocol == ClientApiProtocol::ClaudeKey {
            "x-api-key"
        } else {
            "bearer"
        });
    }
    Ok(value)
}

async fn models(
    connection: ApiConnection,
    protocol: ClientApiProtocol,
) -> Result<Vec<bridge_domain::Model>> {
    let mut request = ApiCatalogRequest {
        base_url: connection.base_url,
        bearer_token: None,
        headers: vec![],
        query_params: vec![],
    };
    if protocol != ClientApiProtocol::Deepseek {
        if !request.base_url.ends_with("/v1") {
            request.base_url.push_str("/v1");
        }
        request
            .headers
            .push(("anthropic-version".into(), "2023-06-01".into()));
    }
    if matches!(
        protocol,
        ClientApiProtocol::ClaudeKey | ClientApiProtocol::ClaudeCliKey
    ) {
        request
            .headers
            .push(("x-api-key".into(), connection.key.to_string()));
    } else {
        request.bearer_token = Some(connection.key.to_string());
    }
    let result = fetch_models(&request).await;
    request.bearer_token.zeroize();
    for (_, value) in &mut request.headers {
        value.zeroize();
    }
    result.map_err(anyhow::Error::msg)
}

fn take_string(value: &mut Value, key: &str) -> Result<String> {
    let Some(Value::String(text)) = value.as_object_mut().and_then(|fields| fields.remove(key))
    else {
        bail!("客户端 API 请求参数无效");
    };
    Ok(text)
}

fn change(family: ClientFamily, operation: &str, mut value: Value) -> Result<ApiArchiveChange> {
    if operation == "remove" {
        let id = take_string(&mut value, "id")?;
        ensure!(value == json!({}), "删除接入请求无效");
        return Ok(ApiArchiveChange::Delete { id });
    }
    ensure!(operation == "save-api", "不支持此客户端账号操作");
    let name = take_string(&mut value, "name")?;
    let mut models = Vec::new();
    if family == ClientFamily::Claude {
        let ids = value
            .as_object_mut()
            .and_then(|fields| fields.remove("models"))
            .context("请填写模型 ID")?;
        models = serde_json::from_value::<Vec<String>>(ids).context("模型列表无效")?;
        ensure!(
            (1..=200).contains(&models.len()) && models.iter().all(|id| valid_model_id(id)),
            "请填写有效模型 ID"
        );
        let mut seen = HashSet::new();
        models.retain(|id| seen.insert(id.clone()));
    }
    let (draft, protocol) = serde_json::from_value::<Draft>(value)
        .map_err(|_| anyhow::anyhow!("客户端 API 配置无效"))?
        .resolve(family)?;
    Ok(ApiArchiveChange::SaveClientApi {
        name,
        draft,
        settings: ClientApiSettings {
            protocol,
            models,
            library: None,
        },
    })
}

impl Console {
    pub(super) async fn client_accounts(&self, mut request: Value) -> Result<Value> {
        ensure!(
            take_string(&mut request, "action")? == "accounts",
            "账号请求无效"
        );
        let family = match take_string(&mut request, "provider")?.as_str() {
            "claude" => ClientFamily::Claude,
            "deepseek" => ClientFamily::Deepseek,
            _ => bail!("客户端类型无效"),
        };
        let entry = request
            .get("entry")
            .is_some()
            .then(|| take_string(&mut request, "entry"))
            .transpose()?;
        let target = Target { family, entry };
        let operation = take_string(&mut request, "operation")?;
        let profiles = self.local_profiles();
        let revision = if operation == "list" {
            ensure!(request == json!({}), "账号列表请求无效");
            None
        } else {
            Some(take_string(&mut request, "expectedRevision")?)
        };
        #[cfg(windows)]
        let reviews = self.native_accounts.clone();
        let project = move |target: &Target, _profiles: &ClientProfiles, archive: ApiArchive| {
            #[cfg(windows)]
            {
                reviews.summary(target, _profiles, archive)
            }
            #[cfg(not(windows))]
            {
                summary(target.family, archive)
            }
        };
        #[cfg(windows)]
        if matches!(operation.as_str(), "switch" | "import-current" | "recover") {
            let revision = revision.context("请刷新接入列表")?;
            let sync_cli = if operation == "switch" && target.default_claude() {
                match request
                    .as_object_mut()
                    .and_then(|map| map.remove("syncLocalCli"))
                {
                    None => false,
                    Some(Value::Bool(sync)) => sync,
                    _ => bail!("本机 CLI 同步选项无效"),
                }
            } else {
                false
            };
            let action = native::Action::parse(family, &operation, request)?;
            let reviews = self.native_accounts.clone();
            let guard = self.acquire_write_gate().await;
            if sync_cli {
                let switch = spawn_blocking(move || {
                    reviews.prepare_cli_sync(target, profiles, revision, action)
                })
                .await??;
                self.release_idle_claude().await?;
                return spawn_blocking(move || {
                    let _guard = guard;
                    switch.apply()
                })
                .await?;
            }
            return spawn_blocking(move || {
                let _guard = guard;
                let archive = reviews
                    .apply(&target, &profiles, &revision, action)
                    .context("无法确认接入状态，请刷新后核对上次操作")?;
                Ok(project(&target, &profiles, archive))
            })
            .await?;
        }
        if !matches!(operation.as_str(), "list" | "edit" | "models-draft") {
            let change = change(family, &operation, request)?;
            let revision = revision.context("请刷新接入列表")?;
            let guard = self.acquire_write_gate().await;
            return spawn_blocking(move || {
                let _guard = guard;
                let scope = target.scope(&profiles)?;
                let updated =
                    ApiArchive::update(&profiles.directory, scope, &revision, change, || {
                        ensure!(target.scope(&profiles)? == scope, "账号入口已变化");
                        Ok(())
                    })?;
                Ok(project(&target, &profiles, updated))
            })
            .await?;
        }
        let _permit = self
            .status_reads
            .try_acquire()
            .context("本机读取请求过多，请稍后重试")?;
        let read = {
            let profiles = profiles.clone();
            let target = target.clone();
            move || -> Result<_> {
                let scope = target.scope(&profiles)?;
                let archive = ApiArchive::read(&profiles.directory, scope)?;
                if let Some(expected) = &revision {
                    archive.require_revision(expected)?;
                }
                ensure!(target.scope(&profiles)? == scope, "账号入口已变化");
                Ok((scope, archive))
            }
        };
        let (scope, archive) = spawn_blocking(read).await??;
        if operation == "list" {
            return Ok(spawn_blocking(move || project(&target, &profiles, archive)).await?);
        }
        if operation == "edit" {
            let id = take_string(&mut request, "id")?;
            ensure!(request == json!({}), "编辑接入请求无效");
            return editor(archive, &id);
        }
        let (draft, protocol) = serde_json::from_value::<Draft>(request)
            .map_err(|_| anyhow::anyhow!("模型草稿无效"))?
            .resolve(family)?;
        let connection = archive.client_connection(draft, protocol)?;
        let expected = archive.revision().to_owned();
        drop(archive);
        let rows = models(connection, protocol).await?;
        spawn_blocking(move || {
            ensure!(target.scope(&profiles)? == scope, "账号入口已变化");
            ApiArchive::read(&profiles.directory, scope)?.require_revision(&expected)?;
            Ok(json!({"models":rows.into_iter().map(|model| model.id).collect::<Vec<_>>()}))
        })
        .await?
    }
}
