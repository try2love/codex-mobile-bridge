use super::{CHANGED, INVALID, LiveCodexThread, Settings, Target};
use crate::{
    api_catalog::read_auth_document,
    catalog::{self, CatalogScope, valid_model_id},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bridge_domain::suggestion;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const UNAVAILABLE: &str = "当前账号或模型未启用原生建议，可改用自定义";
const CONFIG_PATH: &str = "/backend-api/wham/predictions/config";
const LIMIT: usize = 1024 * 1024;

enum Login {
    ChatGpt { id: String, token: String },
    ApiKey(String),
    Provider,
}

pub(super) struct Account {
    pub(super) scope: String,
    pub(super) image: [u8; 32],
    login: Login,
}

fn chatgpt(auth: &Value) -> Result<Login> {
    ensure!(
        auth["auth_mode"].is_null() || auth["auth_mode"] == "chatgpt",
        CHANGED
    );
    let tokens = &auth["tokens"];
    let id = tokens["account_id"].as_str().context(CHANGED)?;
    ensure!(
        (1..=128).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        CHANGED
    );
    let token = tokens["access_token"].as_str().context(CHANGED)?;
    ensure!(
        token.len() <= 32768 && token.split('.').count() == 3,
        CHANGED
    );
    let payload = URL_SAFE_NO_PAD.decode(token.split('.').nth(1).context(CHANGED)?)?;
    let claims: Value = serde_json::from_slice(&payload)?;
    ensure!(
        claims["https://api.openai.com/auth"]["chatgpt_account_id"] == id,
        CHANGED
    );
    Ok(Login::ChatGpt {
        id: id.to_owned(),
        token: token.to_owned(),
    })
}

impl LiveCodexThread {
    pub(super) async fn sample_account(&self) -> Result<Account> {
        let thread = &self.owner.thread;
        let provider = thread.provider.as_str();
        let config = catalog::read_active_catalog_config(
            &self.client,
            CatalogScope::Session {
                cwd: Path::new(thread.cwd.as_str()),
                provider,
            },
        )
        .await?;
        let definition = config
            .effective("model_providers")
            .and_then(|map| map.get(provider))
            .unwrap_or(&Value::Null);
        ensure!(
            config
                .effective("api_key_helper")
                .is_none_or(Value::is_null)
                && config
                    .effective("cli_auth_credentials_store")
                    .is_none_or(|v| v.is_null() || v == "file")
                && [
                    "auth",
                    "aws",
                    "gateway_oauth",
                    "env_key",
                    "env_http_headers",
                    "credential_file"
                ]
                .iter()
                .all(|name| definition[*name].is_null()),
            CHANGED
        );
        let home = self.runtime.home().to_owned();
        let (saved, doc) = tokio::task::spawn_blocking(move || read_auth_document(&home))
            .await?
            .map_err(|_| anyhow::anyhow!(CHANGED))?;
        let route = (
            provider,
            definition,
            config.effective("openai_base_url"),
            config.effective("chatgpt_base_url"),
        );
        let login = if provider != "openai"
            && definition["experimental_bearer_token"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && !s.contains("REDACTED"))
        {
            ensure!(
                definition["base_url"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()),
                CHANGED
            );
            Login::Provider
        } else {
            ensure!(
                provider == "openai" || definition["requires_openai_auth"] == true,
                CHANGED
            );
            if let Some(key) = saved
                .api_key
                .filter(|_| doc["auth_mode"].is_null() || doc["auth_mode"] == "apikey")
            {
                Login::ApiKey(key)
            } else {
                ensure!(
                    provider == "openai"
                        && definition.is_null()
                        && config
                            .effective("chatgpt_base_url")
                            .is_none_or(|v| v.is_null()
                                || matches!(
                                    v.as_str(),
                                    Some(
                                        "https://chatgpt.com/backend-api"
                                            | "https://chatgpt.com/backend-api/"
                                    )
                                ))
                        && config
                            .effective("openai_base_url")
                            .is_none_or(|v| v.is_null() || v == "https://api.openai.com/v1"),
                    CHANGED
                );
                chatgpt(&doc)?
            }
        };
        let identity = match &login {
            Login::ChatGpt { id, .. } => ("chatgpt", id.as_str()),
            Login::ApiKey(key) => ("apikey", key.as_str()),
            Login::Provider => ("provider", ""),
        };
        let scope = hex::encode(Sha256::digest(serde_json::to_vec(&(
            "draft-v1", route, identity,
        ))?));
        let image = Sha256::digest(serde_json::to_vec(&(&scope, saved.digest))?).into();
        Ok(Account {
            scope,
            image,
            login,
        })
    }

    pub(super) async fn verify_sample_login(&self, target: &Target) -> Result<Account> {
        let current = self.sample_account().await?;
        ensure!(
            current.scope == target.account && current.image == target.login,
            CHANGED
        );
        let (kind, expected) = match &current.login {
            Login::ChatGpt { token, .. } => ("chatgpt", token),
            Login::ApiKey(key) => ("apikey", key),
            Login::Provider => return Ok(current),
        };
        let auth = self
            .client
            .request(
                self.owner.proxy_generation,
                "getAuthStatus",
                json!({"includeToken":true,"refreshToken":false}),
                Duration::from_secs(10),
                None,
            )
            .await?;
        ensure!(
            auth["authMethod"] == kind && auth["authToken"].as_str() == Some(expected),
            CHANGED
        );
        Ok(current)
    }
}

struct CachedConfig {
    image: [u8; 32],
    loaded: Instant,
    config: Value,
}

#[derive(Default)]
pub struct NativeConfig(Mutex<Option<CachedConfig>>);

impl NativeConfig {
    pub async fn settings(&self, live: &LiveCodexThread, target: &Target) -> Result<Settings> {
        let mut cache = self.0.lock().await;
        if let Some(saved) = cache.as_ref()
            && saved.image == target.login
            && saved.loaded.elapsed() < Duration::from_secs(300)
        {
            return native_options(&saved.config, &target.model);
        }
        *cache = None;
        let account = live.check_sample(target).await?;
        let Login::ChatGpt { id, token } = account.login else {
            bail!(UNAVAILABLE)
        };
        let config = fetch(&id, &token)
            .await
            .map_err(|_| anyhow::anyhow!(UNAVAILABLE))?;
        let settings = native_options(&config, &target.model)?;
        *cache = Some(CachedConfig {
            image: account.image,
            loaded: Instant::now(),
            config,
        });
        Ok(settings)
    }
}

async fn fetch(id: &str, token: &str) -> Result<Value> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()?;
    let mut response = client
        .get(format!("https://chatgpt.com{CONFIG_PATH}"))
        .bearer_auth(token)
        .header("chatgpt-account-id", id)
        .header("accept", "application/json")
        .header("user-agent", "Codex-Mobile-Bridge")
        .header("referer", "https://chatgpt.com/")
        .header("x-openai-target-path", CONFIG_PATH)
        .header("x-openai-target-route", CONFIG_PATH)
        .send()
        .await?;
    ensure!(response.status() == reqwest::StatusCode::OK, UNAVAILABLE);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= LIMIT, UNAVAILABLE);
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn native_options(data: &Value, parent: &str) -> Result<Settings> {
    ensure!(
        data["is_enabled"] == true
            && data["prompt_version"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
        UNAVAILABLE
    );
    if let Some(excluded) = data.get("unsupported_models") {
        ensure!(
            excluded.as_array().is_some_and(|rows| rows.iter().all(|v| v
                .as_str()
                .is_some_and(|id| valid_model_id(id) && id != parent))),
            UNAVAILABLE
        );
    }
    let field = |name: &str| {
        data.get(name)
            .map_or(Some(""), Value::as_str)
            .context(INVALID)
    };
    let mut prompt = field("prompt_with_schema")?.to_owned();
    if prompt.trim().is_empty() {
        let text = field("prompt")?;
        ensure!(
            !text.trim().is_empty() && suggestion::valid_prompt(text, 16000),
            UNAVAILABLE
        );
        prompt = suggestion::with_schema(text);
    }
    ensure!(suggestion::valid_prompt(&prompt, 16384), INVALID);
    Ok(Settings {
        prompt,
        model: field("prediction_model")?.to_owned(),
        effort: field("prediction_reasoning_effort")?.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_settings_require_an_enabled_parent_and_account_claim() -> Result<()> {
        let claims = json!({"https://api.openai.com/auth":{"chatgpt_account_id":"test"}});
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let mut auth =
            json!({"tokens":{"account_id":"test","access_token":format!("test.{payload}.test")}});
        assert!(chatgpt(&auth).is_ok());
        auth["tokens"]["account_id"] = json!("other");
        assert!(chatgpt(&auth).is_err());
        let mut config = json!({"is_enabled":true,"prompt_version":"1","prompt":"test", "unsupported_models":["excluded"],"prediction_model":"model"});
        let settings = native_options(&config, "allowed")?;
        assert!(settings.prompt.contains("suggestion"));
        assert_eq!(settings.model, "model");
        assert!(native_options(&config, "excluded").is_err());
        config["prompt_with_schema"] = json!("bad\u{0000}prompt");
        assert!(native_options(&config, "allowed").is_err());
        config["is_enabled"] = json!(false);
        assert!(native_options(&config, "allowed").is_err());
        Ok(())
    }
}
