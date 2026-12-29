//! Read the applied Desktop gateway on demand. The Bridge archive and Claude CLI
//! are separate identities and cannot select a Desktop model source.
#[cfg(windows)]
mod native;
use super::{ClientProfiles, Console, models};
use crate::{
    client_profiles::{ClaudeRoots, directory_identity},
    verified_path::{directory_metadata, file_identity, is_reparse, read_verified_file},
};
use anyhow::{Context, Result, bail, ensure};
use bridge_model_catalog::valid_model_id;
use bridge_storage::{ApiConnection, ClientApiProtocol, ClientFamily, ModelCatalogRecord};
#[cfg(windows)]
pub(super) use native::Review;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::task::spawn_blocking;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_BYTES: u64 = 1024 * 1024;
const TTL: u64 = 12 * 60 * 60;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    provider: ClientFamily,
    entry: Option<String>,
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Selector {
    deployment_mode: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Library {
    applied_id: Uuid,
    #[serde(default)]
    entries: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gateway {
    inference_provider: String,
    inference_gateway_base_url: String,
    inference_gateway_api_key: Option<Zeroizing<String>>,
    #[serde(default = "bearer")]
    inference_gateway_auth_scheme: String,
    #[serde(default = "static_key")]
    inference_credential_kind: String,
    #[serde(default)]
    inference_models: Vec<Value>,
}

fn bearer() -> String {
    "bearer".into()
}

fn static_key() -> String {
    "static".into()
}

impl Gateway {
    fn protocol(&self) -> Option<ClientApiProtocol> {
        if self.inference_provider != "gateway" || self.inference_credential_kind != "static" {
            return None;
        }
        match self.inference_gateway_auth_scheme.as_str() {
            "x-api-key" => Some(ClientApiProtocol::ClaudeKey),
            "bearer" => Some(ClientApiProtocol::ClaudeBearer),
            _ => None,
        }
    }
}

struct Source {
    identity: String,
    name: String,
    configured: Vec<Value>,
    connection: Option<(ApiConnection, ClientApiProtocol)>,
}

fn read_json<T: DeserializeOwned>(path: &Path, digest: &mut Sha256, limit: u64) -> Result<T> {
    let parent = directory_identity(path.parent().context("配置目录无效")?)?;
    let metadata = directory_metadata(path)?.context("Claude 配置文件不存在")?;
    ensure!(
        metadata.is_file() && !is_reparse(&metadata),
        "Claude 配置文件无效"
    );
    let before = file_identity(path, &metadata)?;
    ensure!(before.links == 1, "拒绝多重链接的 Claude 配置");
    let bytes = Zeroizing::new(
        read_verified_file(path, Some(&parent), limit, "Claude 配置")?
            .context("Claude 配置文件已变化")?,
    );
    let after = directory_metadata(path)?.context("Claude 配置文件已变化")?;
    ensure!(
        file_identity(path, &after)? == before,
        "Claude 配置文件已变化"
    );
    digest.update(serde_json::to_vec(&(path, parent.object_id))?);
    digest.update(Sha256::digest(&*bytes));
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|_| anyhow::anyhow!("Claude Desktop 配置内容无效"))
}

fn applied(roots: ClaudeRoots) -> Result<Option<Source>> {
    let mut digest = Sha256::new();
    digest.update(b"bridge:claude-desktop:catalog:v1\0");
    let mut mode = None;
    for root in roots.selectors {
        let path = root.join("claude_desktop_config.json");
        if directory_metadata(&path)?.is_none() {
            continue;
        }
        let selector: Selector = read_json(&path, &mut digest, 64 * 1024)?;
        if let Some(current) = selector.deployment_mode {
            ensure!(
                matches!(current.as_str(), "1p" | "3p")
                    && mode.as_ref().is_none_or(|v| v == &current),
                "Claude Desktop 接入模式不明确"
            );
            mode = Some(current);
        }
    }
    if mode.as_deref() != Some("3p") {
        return Ok(None);
    }
    let mut selected = None;
    for root in roots.third_party {
        let library = root.join("configLibrary");
        if directory_metadata(&library)?.is_some() {
            ensure!(selected.is_none(), "存在多个 Claude Desktop 配置库");
            selected = Some(library);
        }
    }
    let library = selected.context("Claude Desktop 配置库不存在")?;
    let meta: Library = read_json(&library.join("_meta.json"), &mut digest, MAX_BYTES)?;
    ensure!(!meta.applied_id.is_nil(), "Claude Desktop 接入无效");
    let id = meta.applied_id.to_string();
    let path = library.join(format!("{id}.json"));
    let config: Gateway = read_json(&path, &mut digest, MAX_BYTES)?;
    ensure!(
        config.inference_provider == "gateway" && !config.inference_gateway_base_url.is_empty(),
        "当前 Claude Desktop 接入不支持查询"
    );
    let protocol = config.protocol();
    let key = config.inference_gateway_api_key.unwrap_or_default();
    let public = |value: &str| key.is_empty() || !value.contains(key.as_str());
    let name = meta
        .entries
        .iter()
        .find(|v| v["id"] == id)
        .and_then(|v| v["name"].as_str())
        .filter(|v| {
            !v.trim().is_empty()
                && v.chars().count() <= 120
                && !v.chars().any(char::is_control)
                && public(v)
        })
        .unwrap_or("Claude API")
        .to_owned();
    let mut seen = HashSet::new();
    let configured = config
        .inference_models
        .iter()
        .filter_map(|v| v.as_str().or_else(|| v["name"].as_str()))
        .filter(|id| valid_model_id(id) && public(id) && seen.insert(*id))
        .take(10000)
        .map(|id| json!({"id":id, "name":id, "efforts":[]}))
        .collect();
    let connection = ApiConnection::new(&config.inference_gateway_base_url, key)
        .ok()
        .zip(protocol);
    Ok(Some(Source {
        identity: hex::encode(digest.finalize()),
        name,
        configured,
        connection,
    }))
}

fn source(profiles: &ClientProfiles, entry: Option<&str>) -> Result<Option<Source>> {
    let roots = profiles.claude_roots(entry)?;
    applied(roots)
        .map_err(|_| anyhow::anyhow!("无法核验 Claude Desktop 当前配置，请检查接入后重试"))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(in crate::desktop) fn desktop_binding(
    profiles: &ClientProfiles,
) -> Option<(&'static str, String)> {
    match source(profiles, None) {
        Ok(Some(source)) if source.connection.is_some() => Some(("api", source.identity)),
        Ok(None) => Some(("official", String::new())),
        // A signed connection can still project history without an account.
        _ => None,
    }
}

fn result(source: &Source, record: Option<ModelCatalogRecord>, failed: bool) -> Result<Value> {
    let mut value = json!({"provider":"claude"});
    let mut group = json!({"surface":"api", "name":source.name});
    if let Some(record) = record {
        value["cache"] =
            json!({"updatedAt":record.updated_at,"state":if failed {"stale"} else {"fresh"}});
        group["source"] = json!("upstream-api");
        group["models"] = json!(record.models);
    } else if !source.configured.is_empty() {
        group["source"] = json!("desktop-config");
        group["models"] = json!(source.configured);
        group["notice"] = json!(if failed {
            "上游模型目录暂不可用；以下是 Claude Desktop 当前配置的模型"
        } else {
            "以下是 Claude Desktop 当前配置的模型；此接入不支持直接查询上游目录"
        });
    } else if failed {
        bail!("上游模型目录刷新失败");
    } else {
        return Ok(
            json!({"models":[],"groups":[],"notice":"当前 Claude Desktop API 接入未提供可读取的模型目录"}),
        );
    }
    if failed {
        value["modelError"] = json!("上游模型目录刷新失败");
    }
    value["models"] = group["models"].clone();
    value["groups"] = Value::Array(vec![group]);
    Ok(value)
}

impl Console {
    pub(in crate::desktop) async fn client_models(&self, value: Value) -> Result<Value> {
        ensure!(
            value.get("entry").is_none_or(Value::is_string),
            "客户端接入实例无效"
        );
        let request: Request =
            serde_json::from_value(value).map_err(|_| anyhow::anyhow!("客户端模型请求无效"))?;
        ensure!(
            request.action == "account" && request.provider == ClientFamily::Claude,
            "此客户端尚未提供当前模型目录"
        );
        let _permit = self
            .status_reads
            .try_acquire()
            .context("本机读取请求过多，请稍后重试")?;
        let _read = self.claude_catalog_read.lock().await;
        let profiles = self.local_profiles();
        let entry = request.entry;
        let (current, cached) = {
            let profiles = profiles.clone();
            let entry = entry.clone();
            spawn_blocking(move || -> Result<_> {
                let current = source(&profiles, entry.as_deref())?;
                let cached = current
                    .as_ref()
                    .filter(|s| s.connection.is_some())
                    .and_then(|s| {
                        profiles
                            .directory
                            .read_claude_model_catalog(&s.identity)
                            .ok()
                            .flatten()
                    });
                if let Some(s) = &current {
                    ensure!(
                        source(&profiles, entry.as_deref())?
                            .is_some_and(|check| check.identity == s.identity),
                        "账号已切换，请重新打开模型设置"
                    );
                }
                Ok((current, cached))
            })
            .await??
        };
        let Some(mut current) = current else {
            #[cfg(all(windows, target_arch = "x86_64"))]
            if matches!(entry.as_deref(), None | Some("claude")) && self.claude_desktop.connected()
            {
                let catalog = self
                    .claude_desktop
                    .read(bridge_providers::claude_desktop::Read::OfficialModels)
                    .await?;
                ensure!(
                    spawn_blocking(move || source(&profiles, entry.as_deref()))
                        .await??
                        .is_none(),
                    "账号已切换，请重新打开模型设置"
                );
                return Ok(catalog);
            }
            return Ok(
                json!({"models":[],"groups":[],"notice":"Claude 官方账号未提供可离线读取的模型目录；连接 Desktop 后已有的缓存仍可查看"}),
            );
        };
        let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let fresh = !request.refresh
            && cached.as_ref().is_some_and(|record| {
                started
                    .checked_sub(record.updated_at)
                    .is_some_and(|age| age < TTL)
            });
        let query = match current.connection.take() {
            Some((connection, protocol)) if !fresh => Some(models(connection, protocol).await),
            _ => None,
        };
        let identity = current.identity.clone();
        let (record, failed) = spawn_blocking(move || -> Result<_> {
            ensure!(
                source(&profiles, entry.as_deref())?.is_some_and(|s| s.identity == identity),
                "账号已切换，请重新打开模型设置"
            );
            match query {
                Some(Ok(models)) => {
                    let record = ModelCatalogRecord {
                        identity,
                        updated_at: started,
                        models,
                    };
                    let _ = profiles.directory.save_claude_model_catalog(record.clone());
                    Ok((Some(record), false))
                }
                Some(Err(_)) => Ok((cached, true)),
                None => Ok((cached, false)),
            }
        })
        .await??;
        result(&current, record, failed)
    }
}
