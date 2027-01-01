use crate::api_catalog::{self, AuthSnapshot};
pub mod creation;
use crate::app_server::AppServerClient;
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use bridge_domain::{
    FastMode, Model, ModelCatalog, ModelSource, Skill, SkillCatalog, SkillCatalogCache,
};
pub(crate) use bridge_model_catalog::valid_model_id;
use bridge_model_catalog::{ApiCatalogRequest, fetch_models};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PAGE_LIMIT: u64 = 100;
const MAX_PAGES: usize = 10;
const MAX_CURSOR_LENGTH: usize = 4096;

// Native providers can advertise levels beyond the built-in Codex presets.
pub(crate) fn valid_effort(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[async_trait]
pub trait CatalogRequests: Send + Sync {
    async fn request(&self, method: &str, params: Value) -> Result<Value>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VerifiedEnvironment {
    Values(BTreeMap<String, String>),
    Unavailable(String),
}

#[derive(Clone, Copy)]
pub(crate) enum CatalogScope<'a> {
    Account,
    Session { cwd: &'a Path, provider: &'a str },
}

pub(crate) struct CatalogConfig {
    params: Value,
    config: Value,
    profile: Value,
    provider: String,
}

impl CatalogConfig {
    pub(crate) fn effective(&self, field: &str) -> Option<&Value> {
        effective_value(&self.config, &self.profile, field)
    }

    pub(crate) fn environment_names(&self) -> Vec<String> {
        environment_names(&self.config, &self.profile, &self.provider)
    }

    async fn unchanged(&self, requester: &dyn CatalogRequests) -> bool {
        requester
            .request("config/read", self.params.clone())
            .await
            .is_ok_and(|response| response.get("config") == Some(&self.config))
    }
}

#[async_trait]
impl CatalogRequests for AppServerClient {
    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        AppServerClient::request(
            self,
            self.generation(),
            method,
            params,
            Duration::from_secs(10),
            None,
        )
        .await
        .map_err(anyhow::Error::new)
    }
}

pub async fn read_with(
    requester: &dyn CatalogRequests,
    cwd: &Path,
    indexed_provider: &str,
) -> Result<ModelCatalog> {
    let scope = CatalogScope::Session {
        cwd,
        provider: indexed_provider,
    };
    let active = read_active_catalog_config(requester, scope).await?;
    read_native_catalog(requester, &active.config, &active.profile, &active.provider).await
}

pub async fn read_active_with(
    requester: &dyn CatalogRequests,
    cwd: &Path,
    indexed_provider: &str,
    home: &Path,
) -> Result<ModelCatalog> {
    read_active_with_environment(requester, cwd, indexed_provider, home, None).await
}

pub async fn read_active_with_environment(
    requester: &dyn CatalogRequests,
    cwd: &Path,
    indexed_provider: &str,
    home: &Path,
    environment: Option<&VerifiedEnvironment>,
) -> Result<ModelCatalog> {
    let scope = CatalogScope::Session {
        cwd,
        provider: indexed_provider,
    };
    let active = read_active_catalog_config(requester, scope).await?;
    read_catalog(requester, &active, home, environment).await
}

pub(crate) async fn read_catalog(
    requester: &dyn CatalogRequests,
    active: &CatalogConfig,
    home: &Path,
    environment: Option<&VerifiedEnvironment>,
) -> Result<ModelCatalog> {
    let CatalogConfig {
        config,
        profile,
        provider,
        ..
    } = active;
    let native = magpie_managed(config, profile, provider)? || configured_catalog(config, profile);
    let use_api = if native {
        false
    } else if custom_provider(config, profile, provider) {
        true
    } else {
        requester
            .request("account/read", json!({"refreshToken":false}))
            .await
            .context("read the active Codex account type")?
            .get("account")
            .and_then(|account| account.get("type"))
            .and_then(Value::as_str)
            == Some("apiKey")
    };
    if !use_api {
        let catalog = read_native_catalog(requester, config, profile, provider).await?;
        if active.params.get("cwd").is_none() {
            ensure!(
                active.unchanged(requester).await,
                "Codex 当前接入已变化，请刷新模型目录"
            );
        }
        return Ok(catalog);
    }

    let (api_request, auth_snapshot) =
        match api_catalog_request(config, profile, provider, home, environment) {
            Ok(value) => value,
            Err(message) => {
                return Ok(api_catalog_result(
                    config,
                    profile,
                    Vec::new(),
                    Some(message),
                ));
            }
        };
    let fetched = fetch_models(&api_request).await;
    let (mut models, mut model_error) = match fetched {
        Ok(models) => (models, None),
        Err(message) => (Vec::new(), Some(message)),
    };
    if model_error.is_none() {
        enrich_api_models(requester, &mut models).await;
    }

    if !active.unchanged(requester).await {
        models.clear();
        model_error = Some("Codex 当前接入已变化，请刷新模型目录".into());
    }
    if let Some(snapshot) = auth_snapshot
        && api_catalog::read_auth_snapshot(home)
            .map(|latest| latest.digest)
            .ok()
            != Some(snapshot.digest)
    {
        models.clear();
        model_error = Some("Codex 当前账号已变化，请刷新模型目录".into());
    }
    Ok(api_catalog_result(config, profile, models, model_error))
}

pub(crate) async fn read_active_catalog_config(
    requester: &dyn CatalogRequests,
    scope: CatalogScope<'_>,
) -> Result<CatalogConfig> {
    // Match identity::read_config for accounts. A recent project can override
    // the provider, and a newly configured account may have no threads at all.
    let mut params = json!({"includeLayers":false});
    let indexed_provider = match scope {
        CatalogScope::Account => "",
        CatalogScope::Session { cwd, provider } => {
            ensure!(
                cwd.is_absolute(),
                "Codex model catalog cwd must be absolute"
            );
            let cwd = cwd
                .to_str()
                .context("Codex model catalog cwd is not valid UTF-8")?;
            ensure!(
                !cwd.chars().any(char::is_control),
                "Codex model catalog cwd contains control characters"
            );
            params["cwd"] = json!(cwd);
            provider
        }
    };
    ensure!(
        indexed_provider.len() <= 200 && !indexed_provider.chars().any(char::is_control),
        "indexed Codex provider is invalid"
    );

    let config_response = requester
        .request("config/read", params.clone())
        .await
        .context("read the active Codex model configuration")?;
    let config = config_response
        .get("config")
        .and_then(Value::as_object)
        .context("Codex config/read returned no config object")?;
    let config = Value::Object(config.clone());
    let profile = selected_profile(&config)?;
    let provider = match effective_value(&config, &profile, "model_provider") {
        None | Some(Value::Null) => "openai",
        Some(Value::String(value)) if value.is_empty() => "openai",
        Some(Value::String(value)) => value.as_str(),
        Some(_) => bail!("active Codex provider is invalid"),
    };
    ensure!(
        provider.len() <= 200
            && !provider.chars().any(char::is_control)
            && !provider.chars().any(char::is_whitespace),
        "active Codex provider is invalid"
    );
    ensure!(
        indexed_provider.is_empty() || indexed_provider == provider,
        "indexed thread provider differs from the active Codex provider"
    );

    let provider = provider.to_owned();
    Ok(CatalogConfig {
        params,
        config,
        profile,
        provider,
    })
}

async fn read_native_catalog(
    requester: &dyn CatalogRequests,
    config: &Value,
    profile: &Value,
    provider: &str,
) -> Result<ModelCatalog> {
    let model_source = if magpie_managed(config, profile, provider)? {
        ModelSource::Magpie
    } else {
        ModelSource::Codex
    };
    let models = read_model_pages(requester).await?;
    let current_model =
        effective_optional_string(config, profile, "model").filter(|value| valid_model_id(value));
    let current_effort = effective_optional_string(config, profile, "model_reasoning_effort")
        .filter(|value| valid_text(value, 200));

    Ok(ModelCatalog {
        kind: "models".into(),
        models,
        model_source,
        current_model,
        current_effort,
        model_error: None,
        fast_mode: FastMode { allowed: false },
    })
}

fn api_catalog_result(
    config: &Value,
    profile: &Value,
    models: Vec<Model>,
    model_error: Option<String>,
) -> ModelCatalog {
    ModelCatalog {
        kind: "models".into(),
        models,
        model_source: ModelSource::Api,
        current_model: effective_optional_string(config, profile, "model")
            .filter(|value| valid_model_id(value)),
        current_effort: effective_optional_string(config, profile, "model_reasoning_effort")
            .filter(|value| valid_text(value, 200)),
        model_error,
        fast_mode: FastMode { allowed: false },
    }
}

fn configured_catalog(config: &Value, profile: &Value) -> bool {
    effective_value(config, profile, "model_catalog_json")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

fn environment_names(config: &Value, profile: &Value, provider: &str) -> Vec<String> {
    let Some(definition) = effective_value(config, profile, "model_providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(provider))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut names = BTreeSet::new();
    if let Some(name) = definition.get("env_key").and_then(Value::as_str)
        && !name.is_empty()
    {
        names.insert(name.to_owned());
    }
    if let Some(headers) = definition
        .get("env_http_headers")
        .and_then(Value::as_object)
    {
        for name in headers
            .values()
            .filter_map(Value::as_str)
            .filter(|name| !name.is_empty())
        {
            names.insert(name.to_owned());
        }
    }
    let has_environment_auth = !names.is_empty();
    let has_explicit_auth = definition
        .get("experimental_bearer_token")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
        || definition
            .get("http_headers")
            .and_then(Value::as_object)
            .is_some_and(|headers| !headers.is_empty());
    let requires_openai_auth = definition
        .get("requires_openai_auth")
        .and_then(Value::as_bool)
        == Some(true)
        || (provider == "openai" && !has_explicit_auth);
    if has_environment_auth
        && requires_openai_auth
        && !names.contains("OPENAI_API_KEY")
        && !has_explicit_auth
    {
        names.insert("OPENAI_API_KEY".into());
    }
    names.into_iter().collect()
}

fn custom_provider(config: &Value, profile: &Value, provider: &str) -> bool {
    if provider != "openai" {
        return true;
    }
    let Some(definition) = effective_value(config, profile, "model_providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(provider))
        .and_then(Value::as_object)
    else {
        return false;
    };
    [
        "base_url",
        "env_key",
        "experimental_bearer_token",
        "http_headers",
        "env_http_headers",
        "auth",
        "gateway_oauth",
        "query_params",
        "aws",
    ]
    .iter()
    .any(|key| definition.get(*key).is_some_and(|value| !value.is_null()))
}

fn api_catalog_request(
    config: &Value,
    profile: &Value,
    provider: &str,
    home: &Path,
    environment: Option<&VerifiedEnvironment>,
) -> std::result::Result<(ApiCatalogRequest, Option<AuthSnapshot>), String> {
    let definition = effective_value(config, profile, "model_providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(provider))
        .and_then(Value::as_object);
    if definition.is_some_and(|definition| {
        ["auth", "gateway_oauth", "aws"]
            .iter()
            .any(|key| definition.get(*key).is_some_and(|value| !value.is_null()))
    }) {
        return Err("此 API 接入使用额外认证配置，请手动填写模型 ID".into());
    }
    let environment_values = match environment {
        Some(VerifiedEnvironment::Values(values)) => Some(values),
        Some(VerifiedEnvironment::Unavailable(message)) => return Err(message.clone()),
        None if !environment_names(config, profile, provider).is_empty() => {
            return Err("无法核验 Codex 守护进程启动环境，请在原生 Codex 中检查 API 接入".into());
        }
        None => None,
    };
    let configured_base = definition
        .and_then(|definition| definition.get("base_url"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            (provider == "openai")
                .then(|| effective_optional_string(config, profile, "openai_base_url"))
                .flatten()
        });
    let base_url = configured_base
        .or_else(|| (provider == "openai").then(|| "https://api.openai.com/v1".into()))
        .ok_or_else(|| "未找到当前 API 地址，请检查接入配置".to_owned())?;

    let mut headers = Vec::new();
    if let Some(configured) = definition
        .and_then(|definition| definition.get("http_headers"))
        .filter(|item| !item.is_null())
    {
        let Some(configured) = configured.as_object() else {
            return Err("API 认证请求头格式无效，请检查接入配置".into());
        };
        for (name, value) in configured {
            let Some(value) = value.as_str() else {
                return Err("API 认证请求头格式无效，请检查接入配置".into());
            };
            headers.push((name.clone(), value.to_owned()));
        }
    }
    if let Some(configured) = definition
        .and_then(|definition| definition.get("env_http_headers"))
        .filter(|item| !item.is_null())
    {
        let Some(configured) = configured.as_object() else {
            return Err("API 环境请求头格式无效，请检查接入配置".into());
        };
        for (name, variable) in configured {
            let Some(variable) = variable.as_str() else {
                return Err("API 环境请求头格式无效，请检查接入配置".into());
            };
            let Some(value) = environment_values.and_then(|values| values.get(variable)) else {
                return Err("未找到当前 API 认证请求头，请检查 Codex 守护进程环境".into());
            };
            headers.push((name.clone(), value.clone()));
        }
    }
    let mut bearer_token = definition
        .and_then(|definition| definition.get("experimental_bearer_token"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if bearer_token.is_none()
        && let (Some(definition), Some(environment_values)) = (definition, environment_values)
        && let Some(variable) = definition.get("env_key").and_then(Value::as_str)
    {
        bearer_token = environment_values.get(variable).cloned();
        if bearer_token.is_none() {
            return Err("未找到当前 API Key，请检查 Codex 守护进程环境".into());
        }
    }
    let requires_openai_auth = definition
        .and_then(|definition| definition.get("requires_openai_auth"))
        .and_then(Value::as_bool)
        == Some(true)
        || (provider == "openai" && headers.is_empty());
    let auth_snapshot = if bearer_token.is_none() && requires_openai_auth {
        if let Some(environment_values) = environment_values {
            bearer_token = environment_values.get("OPENAI_API_KEY").cloned();
            if bearer_token.is_none() {
                return Err("未找到当前 API Key，请检查 Codex 守护进程环境".into());
            }
            None
        } else {
            let snapshot = api_catalog::read_auth_snapshot(home)?;
            if snapshot.api_key.is_none() {
                return Err("未找到当前 API Key，请检查接入配置".into());
            }
            bearer_token = snapshot.api_key.clone();
            Some(snapshot)
        }
    } else {
        None
    };

    let mut query_params = Vec::new();
    if let Some(query) = definition
        .and_then(|definition| definition.get("query_params"))
        .filter(|item| !item.is_null())
    {
        let Some(query) = query.as_object() else {
            return Err("API 查询参数格式无效，请检查接入配置".into());
        };
        for (name, value) in query {
            let value = match value {
                Value::String(value) => value.clone(),
                Value::Bool(value) => value.to_string(),
                Value::Number(value) => value.to_string(),
                _ => return Err("API 查询参数格式无效，请检查接入配置".into()),
            };
            query_params.push((name.clone(), value));
        }
    }

    Ok((
        ApiCatalogRequest {
            base_url,
            bearer_token,
            headers,
            query_params,
        },
        auth_snapshot,
    ))
}

async fn enrich_api_models(requester: &dyn CatalogRequests, models: &mut [Model]) {
    if models.iter().all(|model| !model.efforts.is_empty()) {
        return;
    }
    let Ok(response) = requester
        .request(
            "model/list",
            json!({"cursor":null,"limit":100,"includeHidden":false}),
        )
        .await
    else {
        return;
    };
    let Ok(page) = native_model_page(&response) else {
        return;
    };
    let native = page
        .into_iter()
        .map(|model| (model.id.clone(), model))
        .collect::<std::collections::HashMap<_, _>>();
    for model in models.iter_mut().filter(|model| model.efforts.is_empty()) {
        if let Some(metadata) = native.get(&model.id) {
            model.efforts = metadata.efforts.clone();
            model.default_effort = metadata.default_effort.clone();
        }
    }
}

fn native_skills(response: &Value, cwd: &str) -> Result<(Vec<Skill>, Vec<String>)> {
    let entries = response["data"]
        .as_array()
        .context("Codex skills/list returned an invalid data array")?;
    let mut matching = entries.iter().filter(|entry| entry["cwd"] == cwd);
    let entry = matching
        .next()
        .context("Codex skills/list omitted the requested cwd")?;
    ensure!(
        matching.next().is_none(),
        "Codex skills/list repeated the requested cwd"
    );
    let errors = entry["errors"]
        .as_array()
        .context("Codex skills/list omitted errors")?;
    ensure!(
        errors
            .iter()
            .all(|err| err["message"].is_string() && err["path"].is_string()),
        "Codex skills/list returned an invalid error"
    );
    let rows = entry["skills"]
        .as_array()
        .context("Codex skills/list omitted skills")?;
    let mut paths = HashSet::new();
    let mut skills = Vec::new();
    for row in rows {
        let Some(path) = row["path"].as_str().filter(|path| !path.is_empty()) else {
            continue;
        };
        // Selection is keyed by path. A second row cannot override a disabled one.
        ensure!(
            paths.insert(path),
            "Codex skills/list repeated a skill path"
        );
        let (Some(name), Some(description), Some(scope)) = (
            row["name"].as_str(),
            row["description"].as_str(),
            row["scope"].as_str(),
        ) else {
            continue;
        };
        if row["enabled"] != true
            || name.is_empty()
            || !matches!(scope, "user" | "repo" | "system" | "admin")
        {
            continue;
        }
        let display_name = row["interface"]["displayName"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or(name);
        skills.push(Skill {
            id: hex::encode(Sha256::digest(path.as_bytes())),
            path: path.to_owned(),
            name: name.to_owned(),
            description: description.to_owned(),
            scope: Some(scope.to_owned()),
            display_name: display_name.to_owned(),
        });
    }
    Ok((skills, errors.iter().map(Value::to_string).collect()))
}

pub async fn read_skills_with(
    requester: &dyn CatalogRequests,
    cwd: &Path,
    query: &str,
    offset: u32,
    limit: u16,
    ids: &[String],
    refresh: bool,
) -> Result<SkillCatalog> {
    ensure!(
        cwd.is_absolute(),
        "Codex Skill catalog cwd must be absolute"
    );
    ensure!(
        (1..=500).contains(&limit),
        "Codex Skill catalog limit is invalid"
    );
    ensure!(
        query.len() <= 1024,
        "Codex Skill catalog query is too large"
    );
    ensure!(
        !query.chars().any(char::is_control),
        "Codex Skill catalog query contains control characters"
    );
    let cwd = cwd
        .to_str()
        .context("Codex Skill catalog cwd is not valid UTF-8")?;
    let response = requester
        .request("skills/list", json!({"cwds":[cwd],"forceReload":refresh}))
        .await
        .context("read the native Codex Skill catalog")?;

    let (skills, errors) = native_skills(&response, cwd)?;

    let mut selected_ids = HashSet::new();
    for id in ids {
        if selected_ids.len() == 8 {
            break;
        }
        selected_ids.insert(id.clone());
    }
    let selected_skills = skills
        .iter()
        .filter(|skill| selected_ids.contains(&skill.id))
        .cloned()
        .collect();
    let query = query.trim().to_lowercase();
    let filtered = skills
        .into_iter()
        .filter(|skill| {
            query.is_empty()
                || format!(
                    "{} {} {}",
                    skill.name, skill.display_name, skill.description
                )
                .to_lowercase()
                .contains(&query)
        })
        .collect::<Vec<_>>();
    let total = filtered.len();
    let offset = offset as usize;
    let skills = filtered
        .into_iter()
        .skip(offset)
        .take(limit as usize)
        .collect();
    let updated_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_secs();

    Ok(SkillCatalog {
        kind: "skills".into(),
        skills,
        selected_skills,
        errors,
        total,
        offset,
        limit: limit as usize,
        cache: SkillCatalogCache {
            state: "fresh".into(),
            updated_at,
            bucket_id: None,
            background_refresh: false,
        },
    })
}

pub async fn resolve_skills_for_send_with(
    requester: &dyn CatalogRequests,
    cwd: &Path,
    ids: &[String],
) -> Result<Vec<Skill>> {
    ensure!(ids.len() <= 8, "最多选择 8 个 Skill");
    ensure!(cwd.is_absolute(), "Codex Skill cwd must be absolute");
    let cwd = cwd.to_str().context("Codex Skill cwd is not valid UTF-8")?;
    let identifiers = ids.iter().cloned().collect::<BTreeSet<_>>();
    if identifiers.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(
        identifiers
            .iter()
            .all(|id| { id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) }),
        "Skill 不可用，请刷新列表"
    );
    let response = requester
        .request("skills/list", json!({"cwds":[cwd],"forceReload":true}))
        .await
        .context("刷新 Codex Skill 目录")?;
    let (skills, _) = native_skills(&response, cwd)?;
    let mut available = skills
        .into_iter()
        .map(|skill| (skill.id.clone(), skill))
        .collect::<HashMap<_, _>>();
    identifiers
        .into_iter()
        .map(|id| {
            available
                .remove(&id)
                .with_context(|| "Skill 不可用，请刷新列表")
        })
        .collect()
}

pub(crate) fn selected_profile(config: &Value) -> Result<Value> {
    let Some(name) = config.get("profile") else {
        return Ok(Value::Object(Default::default()));
    };
    if name.is_null() {
        return Ok(Value::Object(Default::default()));
    }
    let name = name
        .as_str()
        .context("Codex selected profile name is invalid")?;
    if name.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let Some(profiles) = config.get("profiles") else {
        return Ok(Value::Object(Default::default()));
    };
    if profiles.is_null() {
        return Ok(Value::Object(Default::default()));
    }
    let profiles = profiles
        .as_object()
        .context("Codex profile table is invalid")?;
    let Some(profile) = profiles.get(name) else {
        return Ok(Value::Object(Default::default()));
    };
    if profile.is_null() {
        return Ok(Value::Object(Default::default()));
    }
    ensure!(profile.is_object(), "Codex selected profile is invalid");
    Ok(profile.clone())
}

pub(crate) fn effective_value<'a>(
    config: &'a Value,
    profile: &'a Value,
    key: &str,
) -> Option<&'a Value> {
    profile.get(key).or_else(|| config.get(key))
}

fn effective_optional_string(config: &Value, profile: &Value, key: &str) -> Option<String> {
    effective_value(config, profile, key)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

pub(crate) fn magpie_managed(config: &Value, profile: &Value, provider: &str) -> Result<bool> {
    if provider == "magpie" {
        return Ok(true);
    }
    let model_catalog = optional_config_string(
        effective_value(config, profile, "model_catalog_json"),
        "Codex model catalog path is invalid",
    )?;
    if let Some(path) = model_catalog
        && path.replace('\\', "/").rsplit('/').next() == Some("magpie-models.json")
    {
        return Ok(true);
    }

    let providers = effective_value(config, profile, "model_providers");
    let definition = if let Some(providers) = providers {
        let providers = providers
            .as_object()
            .context("Codex model provider table is invalid")?;
        match providers.get(provider) {
            Some(definition) => Some(
                definition
                    .as_object()
                    .context("active Codex model provider definition is invalid")?,
            ),
            None => None,
        }
    } else {
        None
    };
    let configured_endpoint = optional_config_string(
        definition.and_then(|definition| definition.get("base_url")),
        "active Codex model provider endpoint is invalid",
    )?;
    let endpoint = if let Some(endpoint) = configured_endpoint {
        Some(endpoint)
    } else if provider == "openai" {
        optional_config_string(
            effective_value(config, profile, "openai_base_url"),
            "active OpenAI endpoint override is invalid",
        )?
    } else {
        None
    };
    Ok(endpoint.is_some_and(is_magpie_endpoint))
}

fn optional_config_string<'a>(
    value: Option<&'a Value>,
    error: &'static str,
) -> Result<Option<&'a str>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.trim().is_empty() => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => bail!("{error}"),
    }
}

fn is_magpie_endpoint(endpoint: &str) -> bool {
    let endpoint = endpoint.trim().trim_end_matches('/');
    [
        "http://localhost:3425",
        "http://localhost:3425/v1",
        "https://localhost:3425",
        "https://localhost:3425/v1",
        "http://127.0.0.1:3425",
        "http://127.0.0.1:3425/v1",
        "https://127.0.0.1:3425",
        "https://127.0.0.1:3425/v1",
        "http://[::1]:3425",
        "http://[::1]:3425/v1",
        "https://[::1]:3425",
        "https://[::1]:3425/v1",
    ]
    .iter()
    .any(|candidate| endpoint.eq_ignore_ascii_case(candidate))
}

async fn read_model_pages(requester: &dyn CatalogRequests) -> Result<Vec<Model>> {
    let mut models = Vec::new();
    let mut identifiers = HashSet::new();
    let mut requested_cursors = HashSet::new();
    let mut cursor: Option<String> = None;

    for page_index in 0..MAX_PAGES {
        if let Some(value) = cursor.as_ref() {
            ensure!(
                requested_cursors.insert(value.clone()),
                "Codex model/list repeated a pagination cursor"
            );
        }
        let response = requester
            .request(
                "model/list",
                json!({"cursor":cursor,"limit":PAGE_LIMIT,"includeHidden":false}),
            )
            .await
            .context("read the native Codex model catalog")?;
        for model in native_model_page(&response)? {
            if identifiers.insert(model.id.clone()) {
                models.push(model);
            }
        }

        let next = match response.get("nextCursor") {
            None | Some(Value::Null) => break,
            Some(Value::String(value)) if value.is_empty() => break,
            Some(Value::String(value)) => {
                ensure!(
                    value.len() <= MAX_CURSOR_LENGTH
                        && !value.chars().any(char::is_control)
                        && !requested_cursors.contains(value),
                    "Codex model/list returned an invalid or repeated cursor"
                );
                value.clone()
            }
            Some(_) => bail!("Codex model/list returned an invalid nextCursor"),
        };
        ensure!(
            page_index + 1 < MAX_PAGES,
            "Codex model/list exceeded the maximum page count"
        );
        cursor = Some(next);
    }

    Ok(models)
}

// In app-server v2, id identifies the catalog row and model is the value to
// send to the runtime. A provider's separate HTTP /models feed has its own schema.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeModel {
    id: String,
    model: String,
    display_name: String,
    description: String,
    hidden: bool,
    is_default: bool,
    default_reasoning_effort: String,
    supported_reasoning_efforts: Vec<NativeEffort>,
    #[serde(default)]
    service_tiers: Vec<NativeTier>,
    default_service_tier: Option<String>,
}

#[derive(Deserialize)]
struct NativeEffort {
    #[serde(rename = "reasoningEffort")]
    level: String,
    #[serde(rename = "description")]
    _description: String,
}

#[derive(Deserialize)]
struct NativeTier {
    id: String,
    name: String,
    #[serde(rename = "description")]
    _description: String,
}

fn native_model_page(response: &Value) -> Result<Vec<Model>> {
    let rows = response["data"]
        .as_array()
        .context("Codex model/list returned an invalid data array")?;
    ensure!(
        rows.len() <= PAGE_LIMIT as usize,
        "Codex model/list exceeded the requested page size"
    );
    let mut models = Vec::new();
    for row in rows {
        ensure!(row.get("visibility").is_none(), "obsolete model visibility");
        let model = NativeModel::deserialize(row)
            .map_err(|_| anyhow::anyhow!("Codex model/list returned an invalid model"))?;
        if let Some(model) = normalize_model(model) {
            models.push(model);
        }
    }
    Ok(models)
}

fn normalize_model(row: NativeModel) -> Option<Model> {
    if row.hidden
        || !valid_model_id(&row.id)
        || !valid_model_id(&row.model)
        || !valid_effort(&row.default_reasoning_effort)
    {
        return None;
    }
    let name = if valid_text(&row.display_name, 512) && !row.display_name.trim().is_empty() {
        row.display_name
    } else {
        row.model.clone()
    };
    let mut efforts = Vec::new();
    for effort in row.supported_reasoning_efforts {
        if valid_effort(&effort.level) && !efforts.contains(&effort.level) {
            efforts.push(effort.level);
        }
    }
    let fast_tier = row.service_tiers.into_iter().find(|tier| {
        !tier.id.is_empty()
            && valid_text(&tier.id, 200)
            && (matches!(tier.id.as_str(), "fast" | "priority")
                || matches!(
                    tier.name.trim().to_ascii_lowercase().as_str(),
                    "fast" | "priority"
                ))
    });
    Some(Model {
        id: row.model,
        name,
        description: if valid_text(&row.description, 4096) {
            row.description
        } else {
            String::new()
        },
        efforts,
        default_effort: Some(row.default_reasoning_effort),
        is_default: row.is_default,
        fast_tier: fast_tier.map(|tier| tier.id),
        default_service_tier: row
            .default_service_tier
            .filter(|s| valid_text(s, 200) && !s.trim().is_empty()),
    })
}

fn valid_text(value: &str, limit: usize) -> bool {
    value.chars().count() <= limit && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod catalog_smoke;

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use std::{collections::VecDeque, sync::Mutex};

    #[cfg(all(windows, target_arch = "x86_64"))]
    use std::path::PathBuf;

    #[cfg(all(windows, target_arch = "x86_64"))]
    struct LiveCatalogRequests {
        client: AppServerClient,
        active_cc_switch_profile: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[async_trait]
    impl CatalogRequests for LiveCatalogRequests {
        async fn request(&self, method: &str, params: Value) -> Result<Value> {
            let response = self
                .client
                .request(
                    self.client.generation(),
                    method,
                    params,
                    Duration::from_secs(10),
                    None,
                )
                .await
                .map_err(anyhow::Error::new)?;
            if method == "config/read" {
                let active = response
                    .get("config")
                    .and_then(|config| config.get("profile"))
                    .and_then(Value::as_str)
                    .is_some_and(|profile| profile.eq_ignore_ascii_case("cc-switch"));
                self.active_cc_switch_profile
                    .store(active, std::sync::atomic::Ordering::Release);
            }
            Ok(response)
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "read-only smoke against the existing Windows Codex daemon"]
    async fn live_windows_profile_catalog_smoke_requires_verified_owner() -> Result<()> {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let home = if let Some(home) = std::env::var_os("CODEX_HOME") {
            PathBuf::from(home)
        } else {
            PathBuf::from(std::env::var_os("USERPROFILE").context("USERPROFILE is unavailable")?)
                .join(".codex")
        };
        let runtime = crate::LocalRuntime::discover(home)?;
        let connected = runtime.connect_existing(Duration::from_secs(5)).await?;
        ensure!(
            connected.owner.is_some(),
            "live catalog smoke requires a verified Windows owner"
        );
        let active_cc_switch_profile = Arc::new(AtomicBool::new(false));
        let requests = LiveCatalogRequests {
            client: connected.client,
            active_cc_switch_profile: active_cc_switch_profile.clone(),
        };
        let result = read_with(&requests, &std::env::current_dir()?, "").await;
        requests.client.close().await;
        let catalog = result?;
        eprintln!(
            "live catalog: {}",
            json!({
                "ownerVerified": true,
                "activeCcSwitchProfile": active_cc_switch_profile.load(Ordering::Acquire),
                "magpieManaged": catalog.model_source == ModelSource::Magpie,
                "modelCount": catalog.models.len()
            })
        );
        Ok(())
    }

    #[derive(Default)]
    struct FakeRequests {
        responses: Mutex<VecDeque<std::result::Result<Value, String>>>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl FakeRequests {
        fn with_responses(responses: impl IntoIterator<Item = Value>) -> Self {
            Self {
                responses: Mutex::new(
                    responses
                        .into_iter()
                        .map(Ok)
                        .collect::<VecDeque<std::result::Result<Value, String>>>(),
                ),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn with_results(
            responses: impl IntoIterator<Item = std::result::Result<Value, String>>,
        ) -> Self {
            Self {
                responses: Mutex::new(responses.into_iter().collect()),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<(String, Value)> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl CatalogRequests for FakeRequests {
        async fn request(&self, method: &str, params: Value) -> Result<Value> {
            self.calls.lock().unwrap().push((method.to_owned(), params));
            match self.responses.lock().unwrap().pop_front() {
                Some(Ok(value)) => Ok(value),
                Some(Err(message)) => Err(anyhow!(message)),
                None => bail!("unexpected request"),
            }
        }
    }

    fn catalog_config(config: Value) -> Value {
        json!({"config":config})
    }

    fn fixture_cwd() -> &'static Path {
        if cfg!(windows) {
            Path::new("C:\\work\\project")
        } else {
            Path::new("/work/project")
        }
    }

    fn native_models(rows: Value, next_cursor: Value) -> Value {
        json!({"data":rows,"nextCursor":next_cursor})
    }

    fn native_model(model: &str, name: &str) -> Value {
        json!({
            "id": format!("catalog-{model}"), "model": model, "displayName": name,
            "description":"", "hidden":false, "isDefault":false,
            "defaultReasoningEffort":"medium", "supportedReasoningEfforts":[]
        })
    }

    pub(super) async fn serve_api_catalog(
        status: &str,
        body: Vec<u8>,
    ) -> Result<(String, tokio::task::JoinHandle<String>)> {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };

        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let status = status.to_owned();
        let task = tokio::spawn(async move {
            let (mut stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(15), listener.accept())
                    .await
                    .expect("catalog request did not reach the loopback service")
                    .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let count = stream.read(&mut buffer).await.unwrap_or_default();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.write_all(&body).await;
            let _ = stream.shutdown().await;
            String::from_utf8_lossy(&request).to_string()
        });
        Ok((format!("http://{address}/v1"), task))
    }

    fn api_profile_config(endpoint: &str) -> Value {
        json!({"config":{
            "model_provider":"bridge_api",
            "model":"route/当前模型",
            "model_reasoning_effort":"high",
            "model_providers":{"bridge_api":{
                "base_url":endpoint,
                "requires_openai_auth":true
            }}
        }})
    }

    #[tokio::test]
    async fn active_api_profile_uses_openai_catalog_without_exposing_credentials() -> Result<()> {
        let body = json!({"data":[{"id":"route/模型","displayName":"路由模型","supportedReasoningEfforts":[{"reasoningEffort":"high"}],"defaultReasoningEffort":"high"}]}).to_string().into_bytes();
        let (endpoint, request) = serve_api_catalog("200 OK", body).await?;
        let config = api_profile_config(&endpoint);
        let requests = FakeRequests::with_responses([config.clone(), config]);
        let home = tempfile::tempdir()?;
        std::fs::write(
            home.path().join("auth.json"),
            br#"{"OPENAI_API_KEY":"fixture-secret"}"#,
        )?;

        let catalog = read_active_with(&requests, fixture_cwd(), "bridge_api", home.path()).await?;
        let request = request.await?;

        assert_eq!(catalog.model_source, ModelSource::Api);
        assert_eq!(catalog.models.len(), 1);
        assert_eq!(catalog.models[0].id, "route/模型");
        assert_eq!(catalog.current_model.as_deref(), Some("route/当前模型"));
        assert_eq!(catalog.current_effort.as_deref(), Some("high"));
        assert!(catalog.model_error.is_none());
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer fixture-secret")
        );
        assert!(!serde_json::to_string(&catalog)?.contains("fixture-secret"));
        assert!(!serde_json::to_string(&catalog)?.contains(&endpoint));
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["config/read", "config/read"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn account_api_options_allow_native_nulls_and_reject_non_maps() -> Result<()> {
        let body = json!({"data":[{"id":"local/模型","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}]});
        let (endpoint, request) = serve_api_catalog("200 OK", serde_json::to_vec(&body)?).await?;
        let mut config = catalog_config(json!({
            "model_provider":"fixture",
            "model_providers":{"fixture":{
                "base_url":endpoint, "http_headers":null, "env_http_headers":null,
                "query_params":null, "env_key":"FIXTURE_KEY"
            }}
        }));
        let requests = FakeRequests::with_responses([config.clone(), config.clone()]);
        let env =
            VerifiedEnvironment::Values(BTreeMap::from([("FIXTURE_KEY".into(), "fixture".into())]));
        let active = read_active_catalog_config(&requests, CatalogScope::Account).await?;
        let result = read_catalog(&requests, &active, Path::new("/missing"), Some(&env)).await?;
        assert!(result.model_error.is_none());
        assert_eq!(result.models[0].id, "local/模型");
        assert!(request.await?.starts_with("GET /v1/models "));
        assert!(
            requests
                .calls()
                .iter()
                .all(|(_, params)| params.get("cwd").is_none())
        );
        for option in ["http_headers", "env_http_headers", "query_params"] {
            config["config"]["model_providers"]["fixture"][option] = json!([]);
            let invalid = api_catalog_request(
                &config["config"],
                &Value::Null,
                "fixture",
                Path::new("/missing"),
                Some(&env),
            );
            assert!(invalid.is_err());
            config["config"]["model_providers"]["fixture"][option] = Value::Null;
        }
        Ok(())
    }

    #[tokio::test]
    async fn account_catalog_uses_the_active_profile_without_a_project_and_rechecks_it()
    -> Result<()> {
        let config = catalog_config(json!({
            "model_provider": "magpie",
            "model_catalog_json": "local-models.json",
            "model": "group/模型",
            "model_providers": {"magpie": {"base_url":"http://127.0.0.1:3425/v1"}}
        }));
        let page = native_models(json!([native_model("group/模型", "模型")]), Value::Null);
        for changed in [false, true] {
            let mut latest = config.clone();
            if changed {
                latest["config"]["model_provider"] = json!("other");
            }
            let requests = FakeRequests::with_responses([config.clone(), page.clone(), latest]);
            let active = read_active_catalog_config(&requests, CatalogScope::Account).await?;
            let result = read_catalog(&requests, &active, Path::new("/missing"), None).await;
            if changed {
                assert!(result.is_err());
            } else {
                let result = result?;
                assert_eq!(result.model_source, ModelSource::Magpie);
                assert_eq!(result.models[0].id, "group/模型");
            }
            let calls = requests.calls();
            assert_eq!(calls.len(), 3);
            assert_eq!(
                calls[0],
                ("config/read".into(), json!({"includeLayers":false}))
            );
            assert_eq!(calls[1].0, "model/list");
            assert_eq!(calls[2], calls[0]);
        }
        Ok(())
    }

    #[tokio::test]
    async fn environment_api_profile_uses_only_verified_snapshot_values() -> Result<()> {
        let body = json!({"data":[{"id":"tenant/model","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}]}).to_string().into_bytes();
        let (endpoint, request) = serve_api_catalog("200 OK", body).await?;
        let config = json!({"config":{
            "model_provider":"bridge_api",
            "model":"tenant/model",
            "model_providers":{"bridge_api":{
                "base_url":endpoint,
                "env_key":"CMB_FIXTURE_API_KEY",
                "env_http_headers":{"X-Tenant":"CMB_FIXTURE_TENANT"}
            }}
        }});
        let requests = FakeRequests::with_responses([config.clone(), config]);
        let environment = VerifiedEnvironment::Values(BTreeMap::from([
            ("CMB_FIXTURE_API_KEY".into(), "daemon-secret".into()),
            ("CMB_FIXTURE_TENANT".into(), "tenant-a".into()),
        ]));
        let catalog = read_active_with_environment(
            &requests,
            fixture_cwd(),
            "bridge_api",
            Path::new("/missing"),
            Some(&environment),
        )
        .await?;
        let request = request.await?;
        assert_eq!(catalog.models.len(), 1);
        let request = request.to_ascii_lowercase();
        assert!(request.contains("authorization: bearer daemon-secret"));
        assert!(request.contains("x-tenant: tenant-a"));
        assert!(!serde_json::to_string(&catalog)?.contains("daemon-secret"));
        assert!(!serde_json::to_string(&catalog)?.contains("CMB_FIXTURE_API_KEY"));
        Ok(())
    }

    #[tokio::test]
    async fn environment_api_profile_without_snapshot_fails_closed() -> Result<()> {
        let config = json!({"config":{
            "model_provider":"bridge_api",
            "model_providers":{"bridge_api":{
                "base_url":"https://models.invalid/v1",
                "env_key":"CMB_FIXTURE_API_KEY"
            }}
        }});
        let requests = FakeRequests::with_responses([config.clone()]);
        let catalog = read_active_with(
            &requests,
            fixture_cwd(),
            "bridge_api",
            Path::new("/missing"),
        )
        .await?;
        assert!(catalog.models.is_empty());
        assert!(
            catalog
                .model_error
                .as_deref()
                .is_some_and(|error| error.contains("守护进程"))
        );
        Ok(())
    }

    #[tokio::test]
    async fn active_magpie_catalog_remains_native_and_profile_changes_discard_api_results()
    -> Result<()> {
        let magpie_config = catalog_config(json!({
            "model_provider":"magpie",
            "model_catalog_json":"C:\\fixture\\magpie-models.json",
            "model":"group/route",
            "model_providers":{"magpie":{"base_url":"http://127.0.0.1:3425/v1"}}
        }));
        let requests = FakeRequests::with_responses([
            magpie_config,
            native_models(json!([native_model("group/route", "Route")]), Value::Null),
        ]);
        let catalog =
            read_active_with(&requests, fixture_cwd(), "magpie", Path::new("/missing")).await?;
        assert_eq!(catalog.model_source, ModelSource::Magpie);
        assert!(catalog.model_error.is_none());
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["config/read", "model/list"]
        );

        let body = json!({"data":[{"id":"route/model","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}]}).to_string().into_bytes();
        let (endpoint, request) = serve_api_catalog("200 OK", body).await?;
        let initial = api_profile_config(&endpoint);
        let changed = catalog_config(json!({
            "model_provider":"other_provider",
            "model_providers":{"other_provider":{"base_url":"https://changed.invalid/v1"}}
        }));
        let requests = FakeRequests::with_responses([initial, changed]);
        let home = tempfile::tempdir()?;
        std::fs::write(
            home.path().join("auth.json"),
            br#"{"OPENAI_API_KEY":"fixture-secret"}"#,
        )?;
        let catalog = read_active_with(&requests, fixture_cwd(), "bridge_api", home.path()).await?;
        let _ = request.await?;
        assert!(catalog.models.is_empty());
        assert!(
            catalog
                .model_error
                .as_deref()
                .is_some_and(|error| error.contains("已变化"))
        );
        Ok(())
    }

    #[tokio::test]
    async fn active_cc_switch_catalog_stays_native_and_api_errors_never_fall_back() -> Result<()> {
        let config = catalog_config(json!({
            "profile":"cc-switch-work",
            "profiles":{"cc-switch-work":{
                "model_provider":"daily-route",
                "model_catalog_json":"C:\\Users\\fixture\\CC-Switch\\models.json",
                "model":"route/模型",
                "model_providers":{"daily-route":{"base_url":"https://models.fixture.invalid/v1"}}
            }}
        }));
        let requests = FakeRequests::with_responses([
            config,
            native_models(json!([native_model("route/模型", "模型")]), Value::Null),
        ]);
        let catalog = read_active_with(
            &requests,
            fixture_cwd(),
            "daily-route",
            Path::new("/missing"),
        )
        .await?;
        assert_eq!(catalog.model_source, ModelSource::Codex);
        assert_eq!(catalog.models[0].id, "route/模型");
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["config/read", "model/list"]
        );

        let (endpoint, _request) = serve_api_catalog("302 Found", Vec::new()).await?;
        let config = api_profile_config(&endpoint);
        let requests = FakeRequests::with_responses([config.clone(), config]);
        let home = tempfile::tempdir()?;
        std::fs::write(
            home.path().join("auth.json"),
            br#"{"OPENAI_API_KEY":"fixture-secret"}"#,
        )?;
        let catalog = read_active_with(&requests, fixture_cwd(), "bridge_api", home.path()).await?;
        assert!(catalog.models.is_empty());
        assert_eq!(catalog.model_source, ModelSource::Api);
        assert!(
            catalog
                .model_error
                .as_deref()
                .is_some_and(|error| error.contains("跳转"))
        );
        assert!(!serde_json::to_string(&catalog)?.contains("fixture-secret"));
        let serialized = serde_json::to_value(&catalog)?;
        assert_eq!(serialized["modelSource"], "api");
        assert_eq!(
            serialized["modelError"],
            catalog.model_error.as_deref().unwrap()
        );
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["config/read", "config/read"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn active_profile_magpie_config_is_read_without_credentials_and_exposes_legacy_shape()
    -> Result<()> {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({
                "model_provider":"openai",
                "model_catalog_json":"models.json",
                "model":"root-model",
                "profiles":{"routed":{
                    "model_provider":"magpie",
                    "model_catalog_json":"C:\\Users\\fixture\\magpie-models.json",
                    "model":"group/auto-gpt-6-1-sol",
                    "model_reasoning_effort":"xhigh"
                }},
                "profile":"routed",
                "model_providers":{"magpie":{"base_url":"https://proxy.example/v1"}}
            })),
            native_models(
                json!([{
                    "id":"catalog-auto", "model":"group/auto-gpt-6-1-sol", "hidden":false,
                    "displayName":"Auto GPT 6.1",
                    "description":"Routing group",
                    "supportedReasoningEfforts":[{"reasoningEffort":"high","description":"High"},{"reasoningEffort":"xhigh","description":"Extra"}],
                    "defaultReasoningEffort":"xhigh",
                    "isDefault":true,
                    "serviceTiers":[{"id":"fast","name":"Fast","description":"Priority"}],
                    "defaultServiceTier":"fast"
                }]),
                Value::Null,
            ),
        ]);

        let result = read_with(&requests, fixture_cwd(), "magpie").await?;

        assert_eq!(result.kind, "models");
        assert_eq!(result.model_source, ModelSource::Magpie);
        assert_eq!(
            result.current_model.as_deref(),
            Some("group/auto-gpt-6-1-sol")
        );
        assert_eq!(result.current_effort.as_deref(), Some("xhigh"));
        assert!(!result.fast_mode.allowed);
        assert_eq!(result.models[0].id, "group/auto-gpt-6-1-sol");
        assert_eq!(result.models[0].name, "Auto GPT 6.1");
        assert_eq!(result.models[0].efforts, vec!["high", "xhigh"]);
        let serialized = serde_json::to_value(&result)?;
        assert_eq!(serialized["kind"], "models");
        assert_eq!(serialized["modelSource"], "magpie");
        assert_eq!(serialized["fastMode"]["allowed"], false);
        assert_eq!(
            serialized["models"][0]
                .as_object()
                .context("serialized model is not an object")?
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec![
                "defaultEffort",
                "defaultServiceTier",
                "description",
                "efforts",
                "fastTier",
                "id",
                "isDefault",
                "name"
            ]
        );

        let calls = requests.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "config/read");
        assert_eq!(
            calls[0].1,
            json!({"includeLayers":false,"cwd":fixture_cwd().to_string_lossy()})
        );
        assert_eq!(calls[1].0, "model/list");
        assert_eq!(
            calls[1].1,
            json!({"cursor":null,"limit":100,"includeHidden":false})
        );
        Ok(())
    }

    #[tokio::test]
    async fn inactive_magpie_definition_does_not_classify_the_current_provider_as_magpie()
    -> Result<()> {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({
                "model_provider":"bridge_api",
                "model_providers":{
                    "magpie":{"base_url":"http://127.0.0.1:3425/v1"},
                    "bridge_api":{"base_url":"https://api.example/v1"}
                },
                "model_catalog_json":"models.json"
            })),
            native_models(json!([]), Value::Null),
        ]);

        let result = read_with(&requests, fixture_cwd(), "bridge_api").await?;

        assert_eq!(result.model_source, ModelSource::Codex);
        assert!(result.models.is_empty());
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|call| call.0.as_str())
                .collect::<Vec<_>>(),
            vec!["config/read", "model/list"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn cc_switch_native_catalog_uses_the_active_profile_without_external_api_fallback()
    -> Result<()> {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({
                "model_provider":"openai",
                "model_catalog_json":"models.json",
                "profile":"cc-switch",
                "profiles":{"cc-switch":{
                    "model_provider":"daily-route",
                    "model_catalog_json":"/home/fixture/.config/cc-switch/models.json",
                    "model":"route/深度思考",
                    "model_reasoning_effort":"high"
                }},
                "model_providers":{"daily-route":{"base_url":"https://models.example/v1"}}
            })),
            native_models(
                json!([{
                    "id":"catalog-deep", "model":"route/深度思考", "hidden":false,
                    "description":"", "isDefault":false, "defaultReasoningEffort":"high",
                    "displayName":"深度思考路由",
                    "supportedReasoningEfforts":[{"reasoningEffort":"high","description":"High"}]
                }]),
                Value::Null,
            ),
        ]);

        let result = read_with(&requests, fixture_cwd(), "daily-route").await?;

        assert_eq!(result.model_source, ModelSource::Codex);
        assert_eq!(result.current_model.as_deref(), Some("route/深度思考"));
        assert_eq!(result.current_effort.as_deref(), Some("high"));
        assert_eq!(result.models[0].id, "route/深度思考");
        assert_eq!(result.models[0].name, "深度思考路由");
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|call| call.0.as_str())
                .collect::<Vec<_>>(),
            vec!["config/read", "model/list"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn magpie_endpoint_precedence_uses_the_active_provider_definition() -> Result<()> {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({
                "model_provider":"openai",
                "openai_base_url":"http://localhost:3425/v1",
                "model_providers":{"openai":{"base_url":"https://api.example/v1"}}
            })),
            native_models(json!([]), Value::Null),
        ]);

        let result = read_with(&requests, fixture_cwd(), "openai").await?;

        assert_eq!(result.model_source, ModelSource::Codex);
        Ok(())
    }

    #[tokio::test]
    async fn openai_legacy_endpoint_detects_magpie_when_no_provider_endpoint_overrides_it()
    -> Result<()> {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({
                "model_provider":"openai",
                "openai_base_url":"http://[::1]:3425/v1",
                "model_providers":{"openai":{"base_url":""}}
            })),
            native_models(json!([]), Value::Null),
        ]);

        let result = read_with(&requests, fixture_cwd(), "openai").await?;

        assert_eq!(result.model_source, ModelSource::Magpie);
        Ok(())
    }

    #[tokio::test]
    async fn model_pages_preserve_unicode_and_routes_filter_hidden_invalid_and_duplicate_ids()
    -> Result<()> {
        let mut hidden = native_model("hidden-model", "Hidden");
        hidden["hidden"] = json!(true);
        let mut last = native_model("last-model", "Last");
        last["supportedReasoningEfforts"] = json!([
            {"reasoningEffort":"high","description":"High"},
            {"reasoningEffort":"high","description":"Repeated"},
            {"reasoningEffort":"invalid level","description":"Invalid"}
        ]);
        let requests = FakeRequests::with_responses([
            catalog_config(json!({
                "model_provider":"openai",
                "model_catalog_json":"magpie-models.json"
            })),
            native_models(
                json!([
                    native_model("group/auto-gpt-6-1-sol", "Routing group"),
                    native_model("xmy:日卡/deepseek-v4.1-flash", "日卡模型"),
                    hidden,
                    native_model("bad model", "Invalid space"),
                    native_model("\n", "Invalid control"),
                    native_model("bad\u{200b}format", "Invalid format"),
                    native_model("duplicate-model", "first")
                ]),
                json!("page-2"),
            ),
            native_models(
                json!([
                    native_model("duplicate-model", "second"),
                    native_model("group/auto-gpt-6-1-sol", "duplicate route"),
                    native_model("new-model", "New model")
                ]),
                json!("page-3"),
            ),
            native_models(json!([last]), Value::Null),
        ]);

        let result = read_with(&requests, fixture_cwd(), "openai").await?;

        assert_eq!(result.model_source, ModelSource::Magpie);
        assert_eq!(
            result
                .models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "group/auto-gpt-6-1-sol",
                "xmy:日卡/deepseek-v4.1-flash",
                "duplicate-model",
                "new-model",
                "last-model"
            ]
        );
        assert_eq!(result.models[2].name, "first");
        assert_eq!(result.models[4].efforts, vec!["high"]);

        let calls = requests.calls();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].0, "config/read");
        assert_eq!(calls[1].1["cursor"], Value::Null);
        assert_eq!(calls[2].1["cursor"], "page-2");
        assert_eq!(calls[3].1["cursor"], "page-3");
        for (method, params) in calls.iter().skip(1) {
            assert_eq!(method, "model/list");
            assert_eq!(params["limit"], PAGE_LIMIT);
            assert_eq!(params["includeHidden"], false);
        }
        Ok(())
    }

    #[tokio::test]
    async fn repeated_cursor_fails_without_fallback_or_more_requests() {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({"model_provider":"magpie"})),
            native_models(json!([]), json!("same")),
            native_models(json!([]), json!("same")),
        ]);

        assert!(read_with(&requests, fixture_cwd(), "magpie").await.is_err());
        assert_eq!(requests.calls().len(), 3);
    }

    #[tokio::test]
    async fn native_models_require_current_rows_even_after_a_valid_page() {
        let valid = native_model("route/model", "Model");
        for field in [
            "id",
            "model",
            "displayName",
            "description",
            "hidden",
            "isDefault",
            "defaultReasoningEffort",
            "supportedReasoningEfforts",
        ] {
            let mut missing = valid.clone();
            missing.as_object_mut().unwrap().remove(field);
            let requests = FakeRequests::with_responses([
                native_models(json!([valid]), json!("page-2")),
                native_models(json!([missing]), Value::Null),
            ]);
            assert!(read_model_pages(&requests).await.is_err(), "{field}");
        }
        let mut obsolete = valid;
        obsolete["visibility"] = json!("hide");
        assert!(native_model_page(&json!({"data":[obsolete]})).is_err());
    }

    #[tokio::test]
    async fn malformed_model_response_fails_without_api_or_account_fallback() {
        let requests = FakeRequests::with_responses([
            catalog_config(json!({"model_provider":"magpie"})),
            json!({"models":[{"id":"fallback-must-not-appear"}]}),
        ]);

        assert!(read_with(&requests, fixture_cwd(), "magpie").await.is_err());
        assert_eq!(
            requests
                .calls()
                .iter()
                .map(|call| call.0.as_str())
                .collect::<Vec<_>>(),
            vec!["config/read", "model/list"]
        );
    }

    #[tokio::test]
    async fn model_list_error_does_not_fall_back_to_api_account_or_another_provider() {
        let requests = FakeRequests::with_results([
            Ok(catalog_config(json!({"model_provider":"magpie"}))),
            Err("native catalog unavailable".into()),
        ]);

        assert!(read_with(&requests, fixture_cwd(), "magpie").await.is_err());
        assert_eq!(requests.calls().len(), 2);
    }

    #[tokio::test]
    async fn ten_unterminated_pages_fail_and_mismatched_index_provider_never_queries_catalog() {
        let mut pages = vec![Ok(catalog_config(json!({"model_provider":"magpie"})))];
        pages.extend((0..MAX_PAGES).map(|index| {
            Ok(native_models(
                json!([]),
                json!(format!("page-{}", index + 1)),
            ))
        }));
        let requests = FakeRequests::with_results(pages);
        assert!(read_with(&requests, fixture_cwd(), "magpie").await.is_err());
        assert_eq!(requests.calls().len(), MAX_PAGES + 1);

        let mismatch = FakeRequests::with_responses([catalog_config(json!({
            "model_provider":"magpie"
        }))]);
        assert!(read_with(&mismatch, fixture_cwd(), "openai").await.is_err());
        assert_eq!(mismatch.calls().len(), 1);
    }

    #[tokio::test]
    async fn invalid_profile_shape_fails_closed_without_listing_models() {
        let requests = FakeRequests::with_responses([catalog_config(json!({
            "profile":"selected",
            "profiles":[{"model_provider":"magpie"}]
        }))]);

        assert!(read_with(&requests, fixture_cwd(), "").await.is_err());
        assert_eq!(requests.calls().len(), 1);
    }

    fn native_skill(name: &str) -> Value {
        json!({
            "name": name, "path": format!("/skills/{name}/SKILL.md"),
            "description": "test skill", "scope": "user", "enabled": true,
            "pluginId": null
        })
    }

    #[tokio::test]
    async fn skill_picker_and_send_require_current_unambiguous_native_permissions() -> Result<()> {
        let cwd = fixture_cwd();
        let skill = native_skill("alpha");
        let id = hex::encode(Sha256::digest(b"/skills/alpha/SKILL.md"));
        let entry = json!({"cwd":cwd,"errors":[],"skills":[skill]});
        let mut invalid = Vec::new();
        for field in ["enabled", "description", "scope", "name", "path"] {
            let mut row = entry.clone();
            row["skills"][0].as_object_mut().unwrap().remove(field);
            invalid.push(row);
        }
        for value in [json!(false), json!("true"), json!(1), Value::Null] {
            let mut row = entry.clone();
            row["skills"][0]["enabled"] = value;
            invalid.push(row);
        }
        let mut old_scope = entry.clone();
        old_scope["skills"][0]["scope"] = json!("project");
        invalid.push(old_scope);
        for row in invalid {
            let data = json!({"data":[row]});
            let requests = FakeRequests::with_responses([data.clone(), data]);
            let ids = std::slice::from_ref(&id);
            let catalog = read_skills_with(&requests, cwd, "", 0, 20, ids, false).await?;
            assert!(
                catalog.skills.is_empty() && catalog.selected_skills.is_empty(),
                "{row}"
            );
            assert!(
                resolve_skills_for_send_with(&requests, cwd, ids)
                    .await
                    .is_err(),
                "{row}"
            );
        }
        let mut disabled = skill.clone();
        disabled["enabled"] = json!(false);
        for data in [
            json!({"data":[entry,entry]}),
            json!({"data":[{"cwd":cwd,"skills":[skill]}]}),
            json!({"data":[{"cwd":cwd,"errors":["legacy"],"skills":[skill]}]}),
            json!({"data":[{"cwd":cwd,"errors":[],"skills":[disabled,skill]}]}),
        ] {
            let requests = FakeRequests::with_responses([data.clone(), data]);
            let ids = std::slice::from_ref(&id);
            assert!(
                read_skills_with(&requests, cwd, "", 0, 20, ids, false)
                    .await
                    .is_err()
            );
            assert!(
                resolve_skills_for_send_with(&requests, cwd, ids)
                    .await
                    .is_err()
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn native_skills_are_scoped_normalized_searched_and_paginated() -> Result<()> {
        let cwd = fixture_cwd();
        let cwd_string = cwd.to_string_lossy();
        let other_cwd = if cfg!(windows) {
            "C:\\work\\other"
        } else {
            "/work/other"
        };
        let requests = FakeRequests::with_responses([json!({"data":[
            {"cwd":cwd_string,"errors":[{"message":"skill warning","path":"/skills/bad.md"}],"skills":[
                {"path":"/skills/alpha.md","name":"alpha","description":"first skill","scope":"user","enabled":true,"interface":{"displayName":"Alpha Skill"}},
                {"path":"/skills/beta.md","name":"beta","description":"second skill","scope":"repo","enabled":true},
                {"path":"/skills/disabled.md","name":"disabled","enabled":false},
                {"path":"","name":"missing path"}
            ]},
            {"cwd":other_cwd,"errors":[],"skills":[
                native_skill("foreign")
            ]}
        ]})]);
        let alpha_id = hex::encode(Sha256::digest(b"/skills/alpha.md"));
        let beta_id = hex::encode(Sha256::digest(b"/skills/beta.md"));
        let catalog = read_skills_with(
            &requests,
            cwd,
            "SECOND",
            0,
            20,
            &[alpha_id.clone(), beta_id.clone()],
            true,
        )
        .await?;

        assert_eq!(catalog.kind, "skills");
        assert_eq!(catalog.total, 1);
        assert_eq!(catalog.skills.len(), 1);
        assert_eq!(catalog.skills[0].id, beta_id);
        assert_eq!(catalog.skills[0].display_name, "beta");
        assert_eq!(catalog.selected_skills.len(), 2);
        assert_eq!(catalog.selected_skills[0].id, alpha_id);
        assert_eq!(catalog.selected_skills[0].display_name, "Alpha Skill");
        assert_eq!(
            catalog.errors,
            vec![json!({"message":"skill warning","path":"/skills/bad.md"}).to_string()]
        );
        assert_eq!(catalog.offset, 0);
        assert_eq!(catalog.limit, 20);
        assert_eq!(catalog.cache.state, "fresh");
        assert_eq!(catalog.cache.bucket_id, None);
        assert!(!catalog.cache.background_refresh);
        assert_eq!(
            requests.calls(),
            vec![(
                "skills/list".into(),
                json!({"cwds":[cwd_string],"forceReload":true})
            )]
        );
        Ok(())
    }

    #[tokio::test]
    async fn native_skills_keep_requested_offset_past_the_result_count() -> Result<()> {
        let cwd = fixture_cwd();
        let cwd_string = cwd.to_string_lossy();
        let requests = FakeRequests::with_responses([json!({"data":[{
            "cwd":cwd_string,
            "errors":[], "skills":[native_skill("alpha")]
        }]})]);
        let catalog = read_skills_with(&requests, cwd, "missing", 23, 20, &[], false).await?;

        assert!(catalog.skills.is_empty());
        assert_eq!(catalog.total, 0);
        assert_eq!(catalog.offset, 23);
        Ok(())
    }

    #[tokio::test]
    async fn send_skill_resolution_refreshes_and_rejects_disabled_or_foreign_entries() -> Result<()>
    {
        let cwd = fixture_cwd();
        let cwd_string = cwd.to_string_lossy();
        let foreign_cwd = if cfg!(windows) {
            "C:\\work\\foreign"
        } else {
            "/work/foreign"
        };
        let alpha_id = hex::encode(Sha256::digest(b"/skills/alpha/SKILL.md"));
        let beta_id = hex::encode(Sha256::digest(b"/skills/beta/SKILL.md"));
        let requests = FakeRequests::with_responses([json!({"data":[
            {"cwd":cwd_string,"errors":[],"skills":[
                native_skill("alpha"),
                native_skill("beta"),
                {"path":"/skills/disabled/SKILL.md","name":"disabled","enabled":false},
                {"path":"","name":"missing-path"},
                {"path":"/skills/missing-name/SKILL.md","name":""}
            ]},
            {"cwd":foreign_cwd,"errors":[],"skills":[
                native_skill("foreign")
            ]}
        ]})]);

        let selected = resolve_skills_for_send_with(
            &requests,
            cwd,
            &[beta_id.clone(), alpha_id.clone(), beta_id.clone()],
        )
        .await?;

        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].id, alpha_id);
        assert_eq!(selected[0].name, "alpha");
        assert_eq!(selected[0].path, "/skills/alpha/SKILL.md");
        assert_eq!(selected[1].id, beta_id);
        assert_eq!(
            requests.calls(),
            vec![(
                "skills/list".into(),
                json!({"cwds":[cwd_string],"forceReload":true})
            )]
        );
        Ok(())
    }

    #[tokio::test]
    async fn send_skill_resolution_fails_closed_before_native_turn_for_unavailable_ids()
    -> Result<()> {
        let cwd = fixture_cwd();
        let identifier = hex::encode(Sha256::digest(b"/skills/missing/SKILL.md"));
        let requests = FakeRequests::with_responses([json!({"data":[{
            "cwd":cwd.to_string_lossy(),
            "errors":[], "skills":[{"path":"/skills/disabled/SKILL.md","name":"disabled","enabled":false}]
        }]})]);

        assert!(
            resolve_skills_for_send_with(&requests, cwd, &[identifier])
                .await
                .is_err()
        );
        assert_eq!(requests.calls().len(), 1);
        assert!(
            resolve_skills_for_send_with(
                &FakeRequests::with_results([Err("offline".into())]),
                cwd,
                &[hex::encode(Sha256::digest(b"/skills/alpha/SKILL.md"))]
            )
            .await
            .is_err()
        );
        assert!(
            requests
                .calls()
                .iter()
                .all(|(method, _)| method != "turn/start")
        );
        assert!(
            resolve_skills_for_send_with(&requests, cwd, &vec!["a".into(); 9])
                .await
                .is_err()
        );
        Ok(())
    }
}
