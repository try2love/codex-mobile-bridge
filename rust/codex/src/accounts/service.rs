//! Read-only preflight for an explicitly confirmed managed-service shutdown.
//! This cannot prove cached credentials or perform an online account write.
use super::NativeAccountConfig;
use crate::{
    ConnectedRuntime, LocalRuntime,
    live::{AppServerRequests, observe_idle_runtime_with},
};
use anyhow::{Context, Result, ensure};
use bridge_platform::CodexSocketOwner;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(5);
const INVALID: &str = "无法核验共享 Codex 服务的路由和进程";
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
    fn api(&self) -> Option<&ApiRoute> {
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

pub struct ServicePreflight {
    runtime: LocalRuntime,
    connection: ConnectedRuntime,
    proxy_pid: u32,
}

impl ServicePreflight {
    pub async fn connect(home: &Path, expected: &CodexSocketOwner) -> Result<Self> {
        let runtime = LocalRuntime::discover(home)?;
        ensure!(runtime.managed_daemon()? == *expected, INVALID);
        let connection = runtime.connect_existing(TIMEOUT).await.context(INVALID)?;
        let owner = connection.owner.as_ref().context(INVALID)?;
        ensure!(
            owner.daemon.pid == expected.pid
                && owner.daemon.creation_token == expected.creation_token
                && owner.daemon.image.as_str() == expected.image
                && owner.daemon.user_identity == expected.user_identity
                && crate::app_server::current_server_version(connection.client.server_info())
                    == Some(owner.selected_version.as_str()),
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

    pub async fn verify(&self, route: &LiveRoute, require_idle: bool) -> Result<()> {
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
        inspect_service(client, route, require_idle).await?;
        self.verify_owner().await
    }

    pub async fn close(&self) {
        self.connection.client.close().await;
    }
}

async fn inspect_service(
    client: &impl AppServerRequests,
    route: &LiveRoute,
    require_idle: bool,
) -> Result<()> {
    let config = client
        .request("config/read", json!({"includeLayers":false}), TIMEOUT)
        .await
        .map_err(|_| anyhow::anyhow!(INVALID))?;
    ensure!(
        route.matches(&config["config"]),
        "共享 Codex 服务的提供商或地址已变化"
    );
    if require_idle {
        observe_idle_runtime_with(client, TIMEOUT)
            .await
            .map_err(|_| anyhow::anyhow!(BUSY))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_server::AppServerError;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RouteServer {
        response: Option<Value>,
        requests: AtomicUsize,
    }

    impl RouteServer {
        fn new(response: Option<Value>) -> Self {
            Self {
                response,
                requests: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl AppServerRequests for RouteServer {
        fn generation(&self) -> u64 {
            1
        }

        async fn request(
            &self,
            method: &str,
            params: Value,
            timeout: Duration,
        ) -> std::result::Result<Value, AppServerError> {
            self.requests.fetch_add(1, Ordering::Relaxed);
            assert_eq!(method, "config/read");
            assert_eq!(params, json!({"includeLayers":false}));
            assert_eq!(timeout, TIMEOUT);
            self.response.clone().ok_or_else(|| {
                AppServerError::Unsupported(
                    "private-test-auth: the native account read failed".into(),
                )
            })
        }
    }

    #[tokio::test]
    async fn shutdown_preflight_only_reads_the_current_config() -> Result<()> {
        let server = RouteServer::new(Some(json!({"config":{
            "chatgpt_base_url":"https://chatgpt.com/backend-api",
            "model_providers":{}
        }})));
        inspect_service(&server, &LiveRoute::Native, false).await?;
        assert_eq!(server.requests.load(Ordering::Relaxed), 1);
        Ok(())
    }

    #[tokio::test]
    async fn shutdown_preflight_requires_the_original_route() {
        for response in [
            json!({}),
            json!({"config":{}}),
            json!({"config":{"chatgpt_base_url":"https://other.invalid","model_providers":{}}}),
            json!({"config":{"chatgpt_base_url":"https://chatgpt.com/backend-api","model_providers":{},"profile":"other"}}),
            json!({"account":{"type":"apiKey"},"requiresOpenaiAuth":true}),
        ] {
            let server = RouteServer::new(Some(response));
            assert!(
                inspect_service(&server, &LiveRoute::Native, false)
                    .await
                    .is_err()
            );
            assert_eq!(server.requests.load(Ordering::Relaxed), 1);
        }
    }

    #[tokio::test]
    async fn shutdown_read_failure_has_no_fallback_and_hides_native_errors() {
        let server = RouteServer::new(None);
        let error = inspect_service(&server, &LiveRoute::Native, false)
            .await
            .unwrap_err();
        assert_eq!(server.requests.load(Ordering::Relaxed), 1);
        assert_eq!(error.to_string(), INVALID);
        assert!(!format!("{error:#}").contains("private-test-auth"));
    }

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
