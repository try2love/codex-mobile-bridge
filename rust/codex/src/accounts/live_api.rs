//! Verify the route and cached login of an existing Windows Codex service.
//! Only file-backed API logins on the same route can rotate in place.
use super::NativeAccountConfig;
use crate::{ConnectedRuntime, LocalRuntime, live::observe_idle_runtime_with};
use anyhow::{Context, Result, ensure};
use bridge_platform::CodexSocketOwner;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(5);
// Codex can proactively check a ChatGPT token even with refreshToken=false.
// Callers recheck the native files after the read and abort if they changed.
const CHATGPT_AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const INVALID: &str = "无法核验共享 Codex 服务的登录和路由";
const BUSY: &str = "共享 Codex 服务有任务或无法核验空闲状态";

pub struct ApiRoute {
    pub base_url: String,
    pub model: String,
}

pub enum LiveRoute {
    Api(ApiRoute),
    SavedChatGpt,
    Native,
}

pub enum LiveLogin<'a> {
    ApiKey(&'a str),
    ChatGpt(&'a str),
    SignedOut,
}

impl ApiRoute {
    pub fn checked(original: NativeAccountConfig, bytes: &[u8]) -> Result<Self> {
        let config = std::str::from_utf8(bytes)?
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        let field = |name: &str| config.get(name).and_then(|v| v.as_str()).context(INVALID);
        let base_url = field("openai_base_url")?.to_owned();
        let model = field("model")?.to_owned();
        ensure!(original.api_config(&base_url, &model)? == bytes, INVALID);
        Ok(Self { base_url, model })
    }
}

impl LiveRoute {
    pub fn api(&self) -> Option<&ApiRoute> {
        match self {
            Self::Api(route) => Some(route),
            _ => None,
        }
    }

    fn matches(&self, config: &Value) -> bool {
        let provider = &config["model_providers"]["bridge_api"];
        let official = || {
            matches!(
                config["chatgpt_base_url"].as_str(),
                Some("https://chatgpt.com/backend-api/" | "https://chatgpt.com/backend-api")
            ) && config["chatgpt_backend_url"].is_null()
                && config["auth_issuer"].is_null()
                && config["auth_base_url"].is_null()
        };
        if !config.is_object()
            || !config["profile"].is_null()
            || (!config["cli_auth_credentials_store"].is_null()
                && config["cli_auth_credentials_store"] != "file")
            || !config["api_key_helper"].is_null()
        {
            return false;
        }
        if matches!(self, Self::Native) {
            return official()
                && (config["model_provider"].is_null() || config["model_provider"] == "openai")
                && (config["openai_base_url"].is_null()
                    || config["openai_base_url"] == "https://api.openai.com/v1")
                && config["model_providers"]
                    .as_object()
                    .is_some_and(|providers| providers.is_empty());
        }
        let routed = if let Some(route) = self.api() {
            config["model_provider"] == "bridge_api"
                && config["model"] == route.model
                && config["openai_base_url"] == route.base_url
                && provider["base_url"] == route.base_url
                && provider["supports_websockets"] == false
        } else {
            config["model_provider"] == "openai"
                && config["openai_base_url"].is_null()
                && provider["base_url"].is_null()
                && provider["supports_websockets"] == true
                && official()
        };
        routed
            && config["cli_auth_credentials_store"] == "file"
            && provider["requires_openai_auth"] == true
            && provider["wire_api"] == "responses"
            && config["model_providers"]["openai"].is_null()
            && [
                "env_key",
                "experimental_bearer_token",
                "auth",
                "gateway_oauth",
                "aws",
                "credential_file",
                "http_headers",
                "env_http_headers",
                "query_params",
            ]
            .iter()
            .all(|field| provider[*field].is_null())
    }
}

pub struct LiveApi {
    runtime: LocalRuntime,
    connection: ConnectedRuntime,
    proxy_pid: u32,
}

impl LiveApi {
    pub async fn connect(home: &Path, expected: &CodexSocketOwner) -> Result<Self> {
        let runtime = LocalRuntime::discover(home)?;
        ensure!(runtime.managed_daemon()? == *expected, INVALID);
        let connection = runtime.connect_existing(TIMEOUT).await.context(INVALID)?;
        let owner = connection.owner.as_ref().context(INVALID)?;
        let version = owner
            .selected_version
            .split_whitespace()
            .next()
            .context(INVALID)?;
        let version = semver::Version::parse(version).context(INVALID)?;
        ensure!(
            owner.daemon.pid == expected.pid
                && owner.daemon.creation_token == expected.creation_token
                && owner.daemon.image.as_str() == expected.image
                && owner.daemon.user_identity == expected.user_identity
                && version >= semver::Version::new(0, 167, 0),
            INVALID
        );
        let proxy_pid = connection.client.proxy_pid().await.context(INVALID)?;
        Ok(Self {
            runtime,
            connection,
            proxy_pid,
        })
    }

    pub fn proxy_pid(&self) -> u32 {
        self.proxy_pid
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let client = &self.connection.client;
        client
            .request(client.generation(), method, params, TIMEOUT, None)
            .await
            .map_err(|_| anyhow::anyhow!(INVALID))
    }

    async fn verify_owner(&self) -> Result<()> {
        let client = &self.connection.client;
        let owner = self.connection.owner.as_ref().context(INVALID)?;
        self.runtime
            .verify_owner(client, owner)
            .await
            .context(INVALID)?;
        ensure!(client.proxy_pid().await == Some(self.proxy_pid), INVALID);
        Ok(())
    }

    pub async fn verify(
        &self,
        route: &LiveRoute,
        login: LiveLogin<'_>,
        require_idle: bool,
    ) -> Result<()> {
        let client = &self.connection.client;
        let owner = self.connection.owner.as_ref().context(INVALID)?;
        let names = [
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "CODEX_ACCESS_TOKEN",
            "OPENAI_BASE_URL",
        ]
        .map(String::from);
        let overrides = self
            .runtime
            .read_verified_environment(client, owner, &names)
            .await
            .context(INVALID)?;
        ensure!(overrides.is_empty(), INVALID);
        let config = self
            .request("config/read", json!({"includeLayers":false}))
            .await?;
        ensure!(
            route.matches(&config["config"]),
            "共享 Codex 服务的提供商或地址已变化"
        );
        // Compare only inside the verified adapter. Never project native auth
        // material into the account snapshot, an RPC error or a receipt.
        let timeout = if matches!(login, LiveLogin::ChatGpt(_)) {
            CHATGPT_AUTH_TIMEOUT
        } else {
            TIMEOUT
        };
        let auth = client
            .request(
                client.generation(),
                "getAuthStatus",
                json!({"includeToken":true,"refreshToken":false}),
                timeout,
                None,
            )
            .await
            .map_err(|_| anyhow::anyhow!("共享 Codex 服务未能确认登录状态"))?;
        let matches = match login {
            LiveLogin::ApiKey(key) => {
                !key.is_empty() && auth["authMethod"] == "apikey" && auth["authToken"] == key
            }
            LiveLogin::ChatGpt(key) => {
                !key.is_empty() && auth["authMethod"] == "chatgpt" && auth["authToken"] == key
            }
            LiveLogin::SignedOut => {
                auth["requiresOpenaiAuth"] == true
                    && auth.get("authMethod").is_some_and(Value::is_null)
                    && auth.get("authToken").is_some_and(Value::is_null)
            }
        };
        ensure!(matches, "共享 Codex 服务的登录与本机文件不一致");
        if require_idle {
            observe_idle_runtime_with(client, TIMEOUT)
                .await
                .map_err(|_| anyhow::anyhow!(BUSY))?;
        }
        self.verify_owner().await
    }

    pub async fn login(
        &self,
        route: &LiveRoute,
        old_key: &str,
        key: &str,
        before_write: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure!(route.api().is_some(), INVALID);
        self.verify(route, LiveLogin::ApiKey(old_key), true).await?;
        before_write()?;
        self.verify_owner().await?;
        let reply = self
            .request("account/login/start", json!({"type":"apiKey","apiKey":key}))
            .await?;
        ensure!(reply["type"] == "apiKey", INVALID);
        Ok(())
    }

    pub async fn close(&self) {
        self.connection.client.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_drain_checks_the_native_endpoint_and_both_provider_routes() {
        let mut config = json!({
            "model_provider":"openai", "cli_auth_credentials_store":"file",
            "chatgpt_base_url":"https://chatgpt.com/backend-api/",
            "model_providers":{"bridge_api":{
                "requires_openai_auth":true, "supports_websockets":true, "wire_api":"responses"
            }}
        });
        let route = LiveRoute::SavedChatGpt;
        assert!(route.matches(&config));
        for field in ["chatgpt_base_url", "openai_base_url", "auth_issuer"] {
            let mut changed = config.clone();
            changed[field] = json!("https://other.invalid/");
            assert!(!route.matches(&changed));
        }
        for provider in ["openai", "bridge_api"] {
            let mut changed = config.clone();
            changed["model_providers"][provider]["base_url"] = json!("https://other.invalid/");
            assert!(!route.matches(&changed));
        }
        config["model_providers"]["bridge_api"]["env_http_headers"] =
            json!({"Authorization":"OVERRIDE"});
        assert!(!route.matches(&config));
    }
}
