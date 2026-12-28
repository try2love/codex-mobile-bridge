use crate::app_server::AppServerClient;
use crate::catalog::{effective_value, magpie_managed, selected_profile};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use bridge_domain::ModelSource;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CodexIdentityKind {
    Chatgpt,
    Api,
    External,
    SignedOut,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexIdentitySnapshot {
    pub status: String,
    pub kind: CodexIdentityKind,
    pub name: String,
    pub email: Option<String>,
    pub plan_type: Option<String>,
    pub profile: Option<String>,
    pub provider: String,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexQuotaSnapshot {
    pub status: &'static str,
    pub identity: CodexIdentitySnapshot,
    pub limits: Vec<CodexQuotaBucket>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexQuotaBucket {
    pub id: String,
    pub name: String,
    pub windows: Vec<CodexQuotaWindow>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CodexQuotaWindowKind {
    Primary,
    Secondary,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexQuotaWindow {
    pub kind: CodexQuotaWindowKind,
    pub remaining_percent: Option<f64>,
    pub window_duration_mins: Option<f64>,
    pub resets_at: Option<f64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexProfileSnapshot {
    pub status: &'static str,
    pub profile: Option<String>,
    pub provider: String,
    pub model: Option<String>,
    pub source: &'static str,
    pub model_source: ModelSource,
    pub owner_verified: bool,
    pub read_only: bool,
    pub token_accessed: bool,
    pub config_write: bool,
}

#[async_trait]
pub trait IdentityRequests: Send + Sync {
    async fn request(&self, method: &str, params: Value) -> Result<Value>;
}

#[async_trait]
impl IdentityRequests for AppServerClient {
    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        AppServerClient::request(
            self,
            self.generation(),
            method,
            params,
            REQUEST_TIMEOUT,
            None,
        )
        .await
        .map_err(anyhow::Error::new)
    }
}

struct IdentityReadState {
    identity: CodexIdentitySnapshot,
    account: Option<Value>,
    route: (String, Option<String>),
}

pub async fn read_with(requester: &dyn IdentityRequests) -> Result<CodexIdentitySnapshot> {
    Ok(read_identity_state_with(requester).await?.identity)
}

async fn read_identity_state_with(requester: &dyn IdentityRequests) -> Result<IdentityReadState> {
    let config_before = read_config(requester).await?;
    let profile_name = optional_text(config_before.get("profile"), 200, "Codex profile")?;
    let profile = selected_profile(&config_before)?;
    let provider = match effective_value(&config_before, &profile, "model_provider") {
        None | Some(Value::Null) => "openai".to_owned(),
        Some(Value::String(value)) if value.is_empty() => "openai".to_owned(),
        Some(Value::String(value)) => value.clone(),
        Some(_) => bail!("Codex active provider is invalid"),
    };
    ensure!(
        valid_text(&provider, 200) && !provider.chars().any(char::is_whitespace),
        "Codex active provider is invalid"
    );
    let model = optional_text(
        effective_value(&config_before, &profile, "model"),
        200,
        "Codex model",
    )?;
    let route = effective_value(&config_before, &profile, "openai_base_url")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let custom = custom_provider(&config_before, &profile, &provider)?;
    let auth_response = if custom {
        None
    } else {
        Some(
            requester
                .request("account/read", json!({"refreshToken":false}))
                .await
                .context("read the current Codex account")?,
        )
    };
    let config_after = read_config(requester).await?;
    ensure!(
        config_before == config_after,
        "Codex configuration changed while reading the active identity"
    );

    let account = auth_response
        .as_ref()
        .and_then(|response| response.get("account"))
        .filter(|account| account.is_object());
    let native_chatgpt = account.is_some_and(|account| {
        auth_response
            .as_ref()
            .is_some_and(|response| account_response_is_native_chatgpt(account, response))
    });

    let email = if native_chatgpt {
        account.and_then(|value| {
            optional_text(value.get("email"), 320, "Codex account email")
                .ok()
                .flatten()
        })
    } else {
        None
    };
    let plan_type = if native_chatgpt {
        account.and_then(|value| {
            optional_text(value.get("planType"), 64, "Codex plan type")
                .ok()
                .flatten()
        })
    } else {
        None
    };
    let (kind, name) = if custom {
        (CodexIdentityKind::External, format!("API · {provider}"))
    } else if native_chatgpt {
        (
            CodexIdentityKind::Chatgpt,
            email.clone().unwrap_or_else(|| "ChatGPT".into()),
        )
    } else if account
        .and_then(|value| value.get("type"))
        .and_then(Value::as_str)
        == Some("apiKey")
    {
        (CodexIdentityKind::Api, format!("API · {provider}"))
    } else {
        (CodexIdentityKind::SignedOut, String::new())
    };

    Ok(IdentityReadState {
        identity: CodexIdentitySnapshot {
            status: "ready".into(),
            kind,
            name,
            email,
            plan_type,
            profile: profile_name,
            provider: provider.clone(),
            model,
        },
        account: auth_response,
        route: (provider, route),
    })
}

pub async fn read_quota_with(requester: &dyn IdentityRequests) -> Result<CodexQuotaSnapshot> {
    let before = read_identity_state_with(requester).await?;
    ensure!(
        before.identity.kind == CodexIdentityKind::Chatgpt,
        "Codex quota requires native ChatGPT authentication"
    );
    let raw = requester
        .request("account/rateLimits/read", Value::Null)
        .await
        .context("read the native Codex quota windows")?;
    let after = read_identity_state_with(requester).await?;
    ensure!(
        before.identity == after.identity
            && before.account == after.account
            && before.route == after.route,
        "Codex identity or route changed while reading quota"
    );
    Ok(CodexQuotaSnapshot {
        status: "ready",
        identity: before.identity,
        limits: normalize_quota_limits(&raw)?,
        updated_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    })
}

fn normalize_quota_limits(raw: &Value) -> Result<Vec<CodexQuotaBucket>> {
    let object = raw
        .as_object()
        .context("Codex quota response is not an object")?;
    let buckets = object
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .map(|value| {
            value
                .iter()
                .map(|(key, value)| (key.clone(), value))
                .collect::<Vec<_>>()
        })
        .or_else(|| {
            object.get("rateLimits").map(|value| {
                vec![(
                    value
                        .get("limitId")
                        .and_then(Value::as_str)
                        .unwrap_or("codex")
                        .to_owned(),
                    value,
                )]
            })
        })
        .unwrap_or_default();
    let mut limits = Vec::new();
    for (key, bucket) in buckets {
        let Some(bucket) = bucket.as_object() else {
            continue;
        };
        let id = if valid_text(&key, 120) {
            key.to_owned()
        } else {
            continue;
        };
        let name = bucket
            .get("limitName")
            .and_then(Value::as_str)
            .filter(|value| valid_text(value, 200))
            .unwrap_or(&id)
            .to_owned();
        let windows = [
            ("primary", CodexQuotaWindowKind::Primary),
            ("secondary", CodexQuotaWindowKind::Secondary),
        ]
        .into_iter()
        .filter_map(|(field, kind)| {
            let value = bucket.get(field)?.as_object()?;
            Some(CodexQuotaWindow {
                kind,
                remaining_percent: value
                    .get("usedPercent")
                    .and_then(finite_number)
                    .map(|used| (100.0 - used).clamp(0.0, 100.0)),
                window_duration_mins: value.get("windowDurationMins").and_then(finite_number),
                resets_at: value.get("resetsAt").and_then(finite_number),
            })
        })
        .collect::<Vec<_>>();
        limits.push(CodexQuotaBucket { id, name, windows });
    }
    Ok(limits)
}

fn finite_number(value: &Value) -> Option<f64> {
    let number = value.as_f64()?;
    number.is_finite().then_some(number)
}

pub async fn read_profile_with(requester: &dyn IdentityRequests) -> Result<CodexProfileSnapshot> {
    let config_before = read_config(requester).await?;
    let profile_name = optional_text(config_before.get("profile"), 200, "Codex profile")?;
    let profile = selected_profile(&config_before)?;
    let provider = match effective_value(&config_before, &profile, "model_provider") {
        None | Some(Value::Null) => "openai".to_owned(),
        Some(Value::String(value)) if value.is_empty() => "openai".to_owned(),
        Some(Value::String(value)) => value.clone(),
        Some(_) => bail!("Codex active provider is invalid"),
    };
    ensure!(
        valid_text(&provider, 200) && !provider.chars().any(char::is_whitespace),
        "Codex active provider is invalid"
    );
    let model = optional_text(
        effective_value(&config_before, &profile, "model"),
        200,
        "Codex model",
    )?;
    let model_source = if magpie_managed(&config_before, &profile, &provider)? {
        ModelSource::Magpie
    } else {
        ModelSource::Codex
    };
    let config_after = read_config(requester).await?;
    ensure!(
        config_before == config_after,
        "Codex configuration changed while reading the active profile"
    );
    Ok(CodexProfileSnapshot {
        status: "ready",
        profile: profile_name,
        provider,
        model,
        source: "codex-app-server",
        model_source,
        owner_verified: false,
        read_only: true,
        token_accessed: false,
        config_write: false,
    })
}

async fn read_config(requester: &dyn IdentityRequests) -> Result<Value> {
    let response = requester
        .request("config/read", json!({"includeLayers":false}))
        .await
        .context("read the active Codex configuration")?;
    response
        .get("config")
        .filter(|config| config.is_object())
        .cloned()
        .context("Codex config/read returned no configuration object")
}

fn custom_provider(config: &Value, profile: &Value, provider: &str) -> Result<bool> {
    if provider != "openai" {
        return Ok(true);
    }
    let Some(providers) = effective_value(config, profile, "model_providers") else {
        return Ok(false);
    };
    if providers.is_null() {
        return Ok(false);
    }
    let providers = providers
        .as_object()
        .context("Codex model provider table is invalid")?;
    let Some(definition) = providers.get(provider) else {
        return Ok(false);
    };
    if definition.is_null() {
        return Ok(false);
    }
    let definition = definition
        .as_object()
        .context("Codex active provider definition is invalid")?;
    Ok([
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
    .any(|key| definition.get(*key).is_some_and(config_value_is_set)))
}

fn config_value_is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|number| number != 0.0),
        Value::String(value) => !value.trim().is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn optional_text(value: Option<&Value>, limit: usize, label: &str) -> Result<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.is_empty() => Ok(None),
        Some(Value::String(value)) if valid_text(value, limit) => Ok(Some(value.clone())),
        Some(Value::String(_)) => bail!("{label} is invalid"),
        Some(_) => bail!("{label} is invalid"),
    }
}

fn valid_text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn account_response_is_native_chatgpt(account: &Value, response: &Value) -> bool {
    account.get("type").and_then(Value::as_str) == Some("chatgpt")
        && response.get("requiresOpenaiAuth").and_then(Value::as_bool) == Some(true)
        && response
            .get("workspaceRouting")
            .and_then(|routing| routing.get("backendOrigin"))
            .and_then(Value::as_str)
            == Some("https://chatgpt.com")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeRequests {
        responses: Mutex<VecDeque<Value>>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl FakeRequests {
        fn new(responses: Vec<Value>) -> Self {
            Self {
                responses: Mutex::new(responses.into()),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl IdentityRequests for FakeRequests {
        async fn request(&self, method: &str, params: Value) -> Result<Value> {
            self.calls.lock().unwrap().push((method.into(), params));
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .context("unexpected app-server request")
        }
    }

    fn native_config() -> Value {
        json!({"config":{"profile":"work","profiles":{"work":{"model":"gpt-fixture"}},
            "model_provider":"openai","openai_base_url":"https://private.invalid/?key=route-secret"}})
    }

    fn native_auth() -> Value {
        json!({"account":{"type":"chatgpt","email":"fixture@example.invalid","planType":"plus",
            "id":"private-account-id"},"requiresOpenaiAuth":true,
            "workspaceRouting":{"backendOrigin":"https://chatgpt.com"},"accessToken":"native-token-secret"})
    }

    #[tokio::test]
    async fn native_chatgpt_identity_is_read_without_refresh_and_secrets_are_not_projected()
    -> Result<()> {
        let fake = FakeRequests::new(vec![native_config(), native_auth(), native_config()]);
        let identity = read_with(&fake).await?;
        assert_eq!(identity.kind, CodexIdentityKind::Chatgpt);
        assert_eq!(identity.email.as_deref(), Some("fixture@example.invalid"));
        assert_eq!(identity.plan_type.as_deref(), Some("plus"));
        assert_eq!(identity.profile.as_deref(), Some("work"));
        assert_eq!(identity.provider, "openai");
        assert_eq!(identity.model.as_deref(), Some("gpt-fixture"));
        let calls = fake.calls.lock().unwrap().clone();
        assert_eq!(
            calls[0],
            ("config/read".into(), json!({"includeLayers":false}))
        );
        assert_eq!(
            calls[1],
            ("account/read".into(), json!({"refreshToken":false}))
        );
        assert_eq!(calls[2].0, "config/read");
        let serialized = serde_json::to_string(&identity)?;
        for secret in [
            "native-token-secret",
            "private-account-id",
            "route-secret",
            "accessToken",
        ] {
            assert!(!serialized.contains(secret));
        }
        Ok(())
    }

    #[tokio::test]
    async fn native_chatgpt_quota_is_typed_and_does_not_project_upstream_fields() -> Result<()> {
        let raw = json!({
            "rateLimitsByLimitId": {
                "codex": {
                    "limitName": "Codex",
                    "primary": {"usedPercent":25,"windowDurationMins":300,"resetsAt":1900000000},
                    "secondary": {"usedPercent":50,"windowDurationMins":10080,"resetsAt":1901000000},
                    "credits": {"balance":"secret-credit"}
                }
            },
            "accessToken":"secret-token"
        });
        let fake = FakeRequests::new(vec![
            native_config(),
            native_auth(),
            native_config(),
            raw,
            native_config(),
            native_auth(),
            native_config(),
        ]);
        let quota = read_quota_with(&fake).await?;
        assert_eq!(quota.identity.kind, CodexIdentityKind::Chatgpt);
        assert_eq!(quota.limits.len(), 1);
        assert_eq!(quota.limits[0].windows[0].remaining_percent, Some(75.0));
        assert_eq!(
            quota.limits[0].windows[1].window_duration_mins,
            Some(10080.0)
        );
        let serialized = serde_json::to_string(&quota)?;
        assert!(!serialized.contains("secret-token"));
        assert!(!serialized.contains("secret-credit"));
        let calls = fake.calls.lock().unwrap().clone();
        assert!(calls.iter().any(|(method, params)| {
            method == "account/rateLimits/read" && params == &Value::Null
        }));
        Ok(())
    }

    #[tokio::test]
    async fn quota_rejects_external_provider_before_rate_limit_request() {
        let config = json!({"config":{"profile":"work","profiles":{"work":{
            "model_provider":"magpie","model":"route/model"
        }}}});
        let fake = FakeRequests::new(vec![config.clone(), config.clone(), config]);
        assert!(read_quota_with(&fake).await.is_err());
        assert!(
            fake.calls
                .lock()
                .unwrap()
                .iter()
                .all(|(method, _)| method == "config/read")
        );
    }

    #[tokio::test]
    async fn quota_fails_closed_when_native_identity_changes_during_read() {
        let changed_auth = json!({"account":{"type":"chatgpt","email":"changed@example.invalid",
            "planType":"plus"},"requiresOpenaiAuth":true,
            "workspaceRouting":{"backendOrigin":"https://chatgpt.com"}});
        let fake = FakeRequests::new(vec![
            native_config(),
            native_auth(),
            native_config(),
            json!({"rateLimits":{}}),
            native_config(),
            changed_auth,
            native_config(),
        ]);
        assert!(read_quota_with(&fake).await.is_err());
    }

    #[tokio::test]
    async fn quota_fails_closed_when_effective_route_changes_during_read() {
        let before = native_config();
        let after = json!({"config":{"profile":"work","profiles":{"work":{"model":"gpt-fixture"}},
            "model_provider":"openai","openai_base_url":"https://changed.invalid/v1"}});
        let fake = FakeRequests::new(vec![
            before.clone(),
            native_auth(),
            before,
            json!({"rateLimits":{}}),
            after.clone(),
            native_auth(),
            after,
        ]);
        assert!(read_quota_with(&fake).await.is_err());
    }

    #[tokio::test]
    async fn active_magpie_profile_is_reported_without_account_rpc_or_route_secrets() -> Result<()>
    {
        let config = json!({"config":{"profile":"magpie-work","profiles":{"magpie-work":{
            "model_provider":"magpie","model":"route/模型",
            "model_providers":{"magpie":{"base_url":"http://127.0.0.1:3425/v1",
                "env_key":"MAGPIE_SECRET"}}}}}});
        let fake = FakeRequests::new(vec![config.clone(), config]);
        let identity = read_with(&fake).await?;
        assert_eq!(identity.kind, CodexIdentityKind::External);
        assert_eq!(identity.profile.as_deref(), Some("magpie-work"));
        assert_eq!(identity.provider, "magpie");
        assert_eq!(identity.model.as_deref(), Some("route/模型"));
        assert_eq!(fake.calls.lock().unwrap().len(), 2);
        assert!(
            fake.calls
                .lock()
                .unwrap()
                .iter()
                .all(|(method, _)| method == "config/read")
        );
        let serialized = serde_json::to_string(&identity)?;
        assert!(!serialized.contains("MAGPIE_SECRET"));
        assert!(!serialized.contains("127.0.0.1"));
        Ok(())
    }

    #[tokio::test]
    async fn active_cc_switch_profile_preserves_provider_model_and_profile_names() -> Result<()> {
        let config = json!({"config":{"profile":"cc-switch-work","profiles":{"cc-switch-work":{
            "model_provider":"daily-route","model":"route/模型-一",
            "model_providers":{"daily-route":{"base_url":"https://provider.invalid/v1",
                "http_headers":{"x-api-key":"provider-secret"}}}}}}});
        let fake = FakeRequests::new(vec![config.clone(), config]);
        let identity = read_with(&fake).await?;
        assert_eq!(identity.kind, CodexIdentityKind::External);
        assert_eq!(identity.profile.as_deref(), Some("cc-switch-work"));
        assert_eq!(identity.provider, "daily-route");
        assert_eq!(identity.model.as_deref(), Some("route/模型-一"));
        let serialized = serde_json::to_string(&identity)?;
        assert!(!serialized.contains("provider-secret"));
        assert!(!serialized.contains("provider.invalid"));
        Ok(())
    }

    #[tokio::test]
    async fn profile_snapshot_reads_only_safe_config_fields_and_marks_magpie_source() -> Result<()>
    {
        let config = json!({"config":{"profile":"magpie-work","profiles":{"magpie-work":{
            "model_provider":"magpie","model":"route/模型",
            "model_providers":{"magpie":{"base_url":"http://127.0.0.1:3425/v1",
                "env_key":"MAGPIE_SECRET"}},
            "api_key":"do-not-project"}}}});
        let fake = FakeRequests::new(vec![config.clone(), config]);
        let snapshot = read_profile_with(&fake).await?;
        assert_eq!(snapshot.profile.as_deref(), Some("magpie-work"));
        assert_eq!(snapshot.provider, "magpie");
        assert_eq!(snapshot.model.as_deref(), Some("route/模型"));
        assert_eq!(snapshot.model_source, ModelSource::Magpie);
        assert_eq!(snapshot.source, "codex-app-server");
        assert!(!snapshot.owner_verified);
        assert!(snapshot.read_only);
        assert!(!snapshot.token_accessed);
        assert!(!snapshot.config_write);
        let calls = fake.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|(method, _)| method == "config/read"));
        let serialized = serde_json::to_string(&snapshot)?;
        for secret in ["MAGPIE_SECRET", "127.0.0.1", "do-not-project"] {
            assert!(!serialized.contains(secret));
        }
        Ok(())
    }

    #[tokio::test]
    async fn profile_snapshot_rejects_configuration_change_without_writes() {
        let before = native_config();
        let after = json!({"config":{"profile":"other","profiles":{"other":{"model":"other"}},
            "model_provider":"openai"}});
        let fake = FakeRequests::new(vec![before, after]);
        assert!(read_profile_with(&fake).await.is_err());
        assert!(
            fake.calls
                .lock()
                .unwrap()
                .iter()
                .all(|(method, _)| method == "config/read")
        );
    }

    #[tokio::test]
    async fn profile_change_during_read_fails_closed() {
        let before = native_config();
        let after = json!({"config":{"profile":"other","profiles":{"other":{"model":"other"}},
            "model_provider":"openai"}});
        let fake = FakeRequests::new(vec![before, native_auth(), after]);
        assert!(read_with(&fake).await.is_err());
    }
}
