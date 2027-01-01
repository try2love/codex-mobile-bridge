use super::{CHANGED, INVALID, LiveCodexThread, Settings, Target};
use crate::{
    api_catalog::read_auth_document,
    catalog::{self, CatalogScope, valid_model_id},
    live::AppServerRequests,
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
    ChatGpt {
        id: String,
        user: String,
        token: String,
    },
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
    let id_token = tokens["id_token"].as_str().context(CHANGED)?;
    ensure!(
        id_token.len() <= 32768 && id_token.split('.').count() == 3,
        CHANGED
    );
    let payload = URL_SAFE_NO_PAD.decode(id_token.split('.').nth(1).context(CHANGED)?)?;
    let id_claims: Value = serde_json::from_slice(&payload)?;
    let identity = &id_claims["https://api.openai.com/auth"];
    let user = identity["chatgpt_user_id"]
        .as_str()
        .or_else(|| identity["user_id"].as_str())
        .filter(|id| {
            (1..=256).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .context(CHANGED)?;
    Ok(Login::ChatGpt {
        id: id.to_owned(),
        user: user.to_owned(),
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
            Login::ChatGpt { id, user, .. } => ("chatgpt", user.as_str(), id.as_str()),
            Login::ApiKey(key) => ("apikey", "", key.as_str()),
            Login::Provider => ("provider", "", ""),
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
        verify_login(&self.client, self.owner.proxy_generation, &current.login).await?;
        Ok(current)
    }
}

async fn verify_login(
    client: &impl AppServerRequests,
    generation: u64,
    login: &Login,
) -> Result<()> {
    ensure!(client.generation() == generation, CHANGED);
    let (id, user) = match login {
        Login::Provider => return Ok(()),
        Login::ApiKey(_) => bail!("当前协议无法核验 API 登录的原生建议归属"),
        Login::ChatGpt { id, user, .. } => (id, user),
    };
    let account = client
        .request(
            "account/read",
            json!({"refreshToken":false}),
            Duration::from_secs(15),
        )
        .await
        .map_err(|_| anyhow::anyhow!(CHANGED))?;
    ensure!(
        client.generation() == generation
            && account["requiresOpenaiAuth"] == true
            && account["account"]["type"] == "chatgpt"
            && account["userId"].as_str() == Some(user.as_str())
            && account["workspaceRouting"]["chatgptAccountId"].as_str() == Some(id.as_str())
            && account["workspaceRouting"]["backendOrigin"] == "https://chatgpt.com"
            && account["workspaceRouting"]["accountRoutingOverride"] == "NO_CONSTRAINT",
        CHANGED
    );
    Ok(())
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
        let Login::ChatGpt { id, token, .. } = account.login else {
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
    use crate::app_server::AppServerError;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    struct AccountServer {
        response: Option<Value>,
        generation: AtomicU64,
        requests: AtomicUsize,
        replace_during_read: bool,
    }

    impl AccountServer {
        fn new(response: Option<Value>) -> Self {
            Self {
                response,
                generation: AtomicU64::new(1),
                requests: AtomicUsize::new(0),
                replace_during_read: false,
            }
        }
    }

    #[async_trait::async_trait]
    impl AppServerRequests for AccountServer {
        fn generation(&self) -> u64 {
            self.generation.load(Ordering::Relaxed)
        }

        async fn request(
            &self,
            method: &str,
            params: Value,
            timeout: Duration,
        ) -> std::result::Result<Value, AppServerError> {
            self.requests.fetch_add(1, Ordering::Relaxed);
            assert_eq!(method, "account/read");
            assert_eq!(params, json!({"refreshToken":false}));
            assert_eq!(timeout, Duration::from_secs(15));
            if self.replace_during_read {
                self.generation.fetch_add(1, Ordering::Relaxed);
            }
            self.response
                .clone()
                .ok_or_else(|| AppServerError::Unsupported("private-test-native-error".into()))
        }
    }

    fn login() -> Login {
        Login::ChatGpt {
            id: "workspace".into(),
            user: "member".into(),
            token: "private-test-token".into(),
        }
    }

    fn current_account() -> Value {
        json!({"account":{"type":"chatgpt","email":null,"planType":"plus"},
            "requiresOpenaiAuth":true,"userId":"member",
            "workspaceRouting":{"chatgptAccountId":"workspace","backendOrigin":"https://chatgpt.com","accountRoutingOverride":"NO_CONSTRAINT"}})
    }

    #[tokio::test]
    async fn sample_login_uses_current_user_and_workspace_without_token_export() -> Result<()> {
        let server = AccountServer::new(Some(current_account()));
        verify_login(&server, 1, &login()).await?;
        assert_eq!(server.requests.load(Ordering::Relaxed), 1);
        Ok(())
    }

    #[tokio::test]
    async fn sample_login_rejects_other_members_workspaces_routes_and_old_shapes() {
        let mut replies = vec![
            json!({}),
            json!({"authMethod":"chatgpt","authToken":"private-test-token"}),
        ];
        for (path, value) in [
            ("/userId", json!("another-member")),
            ("/userId", Value::Null),
            (
                "/workspaceRouting/chatgptAccountId",
                json!("another-workspace"),
            ),
            ("/workspaceRouting/chatgptAccountId", Value::Null),
            (
                "/workspaceRouting/backendOrigin",
                json!("https://other.invalid"),
            ),
            ("/workspaceRouting/accountRoutingOverride", json!("us")),
            ("/account/type", json!("apiKey")),
            ("/requiresOpenaiAuth", json!(false)),
        ] {
            let mut account = current_account();
            *account.pointer_mut(path).unwrap() = value;
            replies.push(account);
        }
        for response in replies {
            let server = AccountServer::new(Some(response));
            assert!(verify_login(&server, 1, &login()).await.is_err());
            assert_eq!(server.requests.load(Ordering::Relaxed), 1);
        }
    }

    #[tokio::test]
    async fn api_login_does_not_infer_a_cache_key_or_start_a_fallback() -> Result<()> {
        let server = AccountServer::new(None);
        let error = verify_login(&server, 1, &Login::ApiKey("private-test-key".into()))
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "当前协议无法核验 API 登录的原生建议归属");
        assert!(!format!("{error:#}").contains("private-test-key"));
        verify_login(&server, 1, &Login::Provider).await?;
        assert_eq!(server.requests.load(Ordering::Relaxed), 0);
        Ok(())
    }

    #[tokio::test]
    async fn sample_login_rejects_replaced_connections_and_redacts_read_errors() {
        let server = AccountServer::new(None);
        let error = verify_login(&server, 1, &login()).await.unwrap_err();
        assert_eq!(error.to_string(), CHANGED);
        assert!(!format!("{error:#}").contains("private-test-native-error"));
        assert_eq!(server.requests.load(Ordering::Relaxed), 1);
        let mut server = AccountServer::new(Some(current_account()));
        assert!(verify_login(&server, 2, &login()).await.is_err());
        assert_eq!(server.requests.load(Ordering::Relaxed), 0);
        server.replace_during_read = true;
        assert!(verify_login(&server, 1, &login()).await.is_err());
        assert_eq!(server.requests.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn native_settings_require_an_enabled_parent_and_account_claim() -> Result<()> {
        let claims = json!({"https://api.openai.com/auth":{"chatgpt_account_id":"test"}});
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let mut auth = json!({"tokens":{"account_id":"test","access_token":format!("test.{payload}.test"),
                "id_token":format!("test.{}.test", URL_SAFE_NO_PAD.encode(json!({"https://api.openai.com/auth":{"chatgpt_user_id":"test-user"}}).to_string()))}});
        assert!(chatgpt(&auth).is_ok());
        let mut missing_user = auth.clone();
        missing_user["tokens"]["id_token"] = json!(format!("test.{payload}.test"));
        assert!(chatgpt(&missing_user).is_err());
        missing_user["tokens"]["id_token"] = Value::Null;
        assert!(chatgpt(&missing_user).is_err());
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
