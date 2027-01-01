use crate::app_server::AppServerClient;
use crate::catalog::{effective_value, magpie_managed, selected_profile};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use bridge_domain::ModelSource;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
    /// Used only for local identity comparisons and the opaque read-only row ID.
    #[serde(skip)]
    pub workspace_fingerprint: Option<[u8; 32]>,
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
    let (email, plan_type, workspace_fingerprint) = match &auth_response {
        Some(response) if response["account"]["type"] == "chatgpt" => {
            let account = &response["account"];
            let email = account
                .get("email")
                .context("Missing Codex account email field")?;
            let plan = optional_text(account.get("planType"), 64, "Codex plan type")?
                .context("Missing Codex plan type")?;
            (
                optional_text(Some(email), 320, "Codex account email")?,
                Some(plan),
                Some(chatgpt_workspace_fingerprint(response)?),
            )
        }
        _ => (None, None, None),
    };
    let (kind, name) = if custom {
        (CodexIdentityKind::External, format!("API · {provider}"))
    } else if workspace_fingerprint.is_some() {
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
            workspace_fingerprint,
            profile: profile_name,
            provider: provider.clone(),
            model,
        },
        account: auth_response,
        route: (provider, route),
    })
}

pub(crate) fn quota_read_params() -> Value {
    json!({"excludeResetCreditDetails":true})
}

pub async fn read_quota_with(requester: &dyn IdentityRequests) -> Result<CodexQuotaSnapshot> {
    let before = read_identity_state_with(requester).await?;
    ensure!(
        before.identity.kind == CodexIdentityKind::Chatgpt,
        "Codex quota requires native ChatGPT authentication"
    );
    let raw = requester
        .request("account/rateLimits/read", quota_read_params())
        .await
        .context("read the native Codex quota windows")?;
    let after = read_identity_state_with(requester).await?;
    ensure!(
        before.identity == after.identity
            && before.account == after.account
            && before.route == after.route,
        "Codex identity or route changed while reading quota"
    );
    if !raw["accountId"].is_null() {
        let account = before.account.as_ref().context("Missing Codex account")?;
        ensure!(
            raw["accountId"] == account["workspaceRouting"]["chatgptAccountId"],
            "Codex quota belongs to a different workspace"
        );
    }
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
    let buckets = raw
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .context("Codex quota requires rateLimitsByLimitId")?;
    let mut limits = Vec::with_capacity(buckets.len());
    for (id, bucket) in buckets {
        ensure!(
            valid_text(id, 120)
                && id.trim() == id
                && bucket.is_object()
                && (bucket["limitId"].is_null() || bucket["limitId"] == id.as_str()),
            "Invalid Codex quota bucket"
        );
        let name = optional_text(bucket.get("limitName"), 200, "Codex quota name")?
            .unwrap_or_else(|| id.clone());
        let mut windows = Vec::new();
        for (field, kind) in [
            ("primary", CodexQuotaWindowKind::Primary),
            ("secondary", CodexQuotaWindowKind::Secondary),
        ] {
            let value = &bucket[field];
            if value.is_null() {
                continue;
            }
            let used = value["usedPercent"]
                .as_i64()
                .and_then(|number| i32::try_from(number).ok())
                .context("Invalid Codex quota usedPercent")?;
            windows.push(CodexQuotaWindow {
                kind,
                remaining_percent: Some((100.0 - f64::from(used)).clamp(0.0, 100.0)),
                window_duration_mins: quota_integer(&value["windowDurationMins"])?,
                resets_at: quota_integer(&value["resetsAt"])?,
            });
        }
        limits.push(CodexQuotaBucket {
            id: id.clone(),
            name,
            windows,
        });
    }
    Ok(limits)
}

fn quota_integer(value: &Value) -> Result<Option<f64>> {
    if value.is_null() {
        return Ok(None);
    }
    let number = value
        .as_i64()
        .context("Invalid Codex quota window timestamp or duration")?;
    Ok(Some(number as f64))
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

fn chatgpt_workspace_fingerprint(response: &Value) -> Result<[u8; 32]> {
    let routing = &response["workspaceRouting"];
    let workspace = routing["chatgptAccountId"]
        .as_str()
        .filter(|id| valid_text(id, 320) && id.trim() == *id)
        .context("Missing Codex workspace identity")?;
    let policy = routing["accountRoutingOverride"].as_str();
    ensure!(
        response["requiresOpenaiAuth"] == true
            && routing["backendOrigin"] == "https://chatgpt.com"
            && matches!(policy, Some("NO_CONSTRAINT" | "us" | "us_cr")),
        "Invalid Codex workspace routing"
    );
    let user = optional_text(response.get("userId"), 320, "Codex user ID")?;
    let mut hash = Sha256::new();
    hash.update(b"codex-mobile-bridge:workspace:v1\0");
    hash.update(serde_json::to_vec(&(workspace, user, policy))?);
    Ok(hash.finalize().into())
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
            "userId":"private-user-id",
            "workspaceRouting":{"backendOrigin":"https://chatgpt.com",
                "chatgptAccountId":"private-workspace-id","accountRoutingOverride":"NO_CONSTRAINT"},
            "accessToken":"native-token-secret"})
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
            "private-workspace-id",
            "private-user-id",
            "workspaceFingerprint",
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
            "accountId":"private-workspace-id",
            "rateLimits":{"primary":{"usedPercent":99}},
            "rateLimitsByLimitId": {
                "codex": {
                    "limitId": "codex",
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
        assert!(!serialized.contains("private-workspace-id"));
        let calls = fake.calls.lock().unwrap().clone();
        assert!(calls.iter().any(|(method, params)| {
            method == "account/rateLimits/read"
                && params == &json!({"excludeResetCreditDetails":true})
        }));
        Ok(())
    }

    #[tokio::test]
    async fn quota_requires_current_workspace_routing_before_the_usage_request() {
        for field in [
            "chatgptAccountId",
            "accountRoutingOverride",
            "backendOrigin",
        ] {
            let mut auth = native_auth();
            auth["workspaceRouting"]
                .as_object_mut()
                .unwrap()
                .remove(field);
            let fake = FakeRequests::new(vec![native_config(), auth, native_config()]);
            assert!(read_quota_with(&fake).await.is_err());
            assert!(
                !fake
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(method, _)| method == "account/rateLimits/read")
            );
        }
    }

    #[tokio::test]
    async fn quota_rejects_legacy_malformed_or_unrelated_buckets_without_retry() {
        let legacy = json!({"primary":{"usedPercent":10}});
        for response in [
            json!({"rateLimits":legacy}),
            json!({"rateLimits":legacy,"rateLimitsByLimitId":null}),
            json!({"rateLimits":legacy,"rateLimitsByLimitId":[]}),
            json!({"rateLimitsByLimitId":{"codex":null}}),
            json!({"rateLimitsByLimitId":{"codex":{"limitId":"other"}}}),
            json!({"rateLimitsByLimitId":{"codex":legacy,"other":{"primary":{}}}}),
            json!({"rateLimitsByLimitId":{"codex":{"secondary":{"usedPercent":1.5}}}}),
            json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":1,"resetsAt":"today"}}}}),
            json!({"accountId":"other-workspace","rateLimitsByLimitId":{"codex":legacy}}),
        ] {
            let fake = FakeRequests::new(vec![
                native_config(),
                native_auth(),
                native_config(),
                response.clone(),
                native_config(),
                native_auth(),
                native_config(),
            ]);
            assert!(read_quota_with(&fake).await.is_err(), "accepted {response}");
            let calls = fake.calls.lock().unwrap();
            assert_eq!(
                calls
                    .iter()
                    .filter(|(method, _)| method == "account/rateLimits/read")
                    .count(),
                1
            );
        }
    }

    #[tokio::test]
    async fn quota_cache_does_not_cross_workspaces_or_users_with_the_same_email() -> Result<()> {
        use crate::accounts::{AccountUsageCache, readonly_accounts_snapshot};

        let read = |auth: Value| async move {
            let fake = FakeRequests::new(vec![native_config(), auth, native_config()]);
            readonly_accounts_snapshot(&read_with(&fake).await?)
        };
        let first = read(native_auth()).await?;
        let id = first["activeId"].as_str().unwrap();
        let cache = AccountUsageCache::default();
        let home = std::path::Path::new("same-home");
        let fake = FakeRequests::new(vec![
            native_config(),
            native_auth(),
            native_config(),
            json!({"accountId":null,"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":10}}}}),
            native_config(),
            native_auth(),
            native_config(),
        ]);
        let quota = read_quota_with(&fake).await?;
        cache
            .details(home, "desktop", first.clone(), id, false, async {
                Ok(quota.clone())
            })
            .await?;
        for field in ["/workspaceRouting/chatgptAccountId", "/userId"] {
            let mut auth = native_auth();
            *auth.pointer_mut(field).unwrap() = json!("another-private-id");
            let next = read(auth).await?;
            assert_ne!(first["activeId"], next["activeId"]);
            assert_ne!(
                first["loginAccount"]["accountKey"],
                next["loginAccount"]["accountKey"]
            );
            assert!(!next.to_string().contains("another-private-id"));
            let next_id = next["activeId"].as_str().unwrap();
            assert!(
                cache
                    .details(home, "desktop", next.clone(), next_id, false, async {
                        Ok(quota.clone())
                    })
                    .await
                    .is_err()
            );
        }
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
        let mut changed_auth = native_auth();
        changed_auth["account"]["email"] = json!("changed@example.invalid");
        let fake = FakeRequests::new(vec![
            native_config(),
            native_auth(),
            native_config(),
            json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":10}}}}),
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
            json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":10}}}}),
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
