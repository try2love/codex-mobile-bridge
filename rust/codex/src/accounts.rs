use crate::{CodexIdentityKind, CodexIdentitySnapshot, CodexQuotaSnapshot};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

pub use bridge_model_catalog::valid_model_id;

mod discovery;
pub use discovery::{LocalApiCandidate, local_api_candidates};
#[cfg(windows)]
mod service;
#[cfg(windows)]
pub use service::{ApiRoute, LiveRoute, ServicePreflight};
#[cfg(windows)]
mod drain;
#[cfg(windows)]
pub use drain::{DaemonDrain, supports_drain};
#[cfg(windows)]
mod selection;
#[cfg(windows)]
pub use selection::NativeAccountConfig;

/// Only explicit requests for the API editor use these credentials. A native
/// session's model list must still come from its verified runtime.
pub async fn api_models(base_url: &str, key: &str) -> Result<Vec<bridge_domain::Model>> {
    let request = bridge_model_catalog::ApiCatalogRequest {
        base_url: base_url.to_owned(),
        bearer_token: Some(key.to_owned()),
        headers: Vec::new(),
        query_params: Vec::new(),
    };
    let models = bridge_model_catalog::fetch_models(&request)
        .await
        .map_err(anyhow::Error::msg)?;
    ensure!(
        !serde_json::to_string(&models)?.contains(key),
        "上游模型列表包含敏感内容"
    );
    Ok(models)
}

pub fn readonly_accounts_snapshot(identity: &CodexIdentitySnapshot) -> Result<Value> {
    ensure!(identity.status == "ready", "Codex 身份状态尚未就绪");
    let kind = identity_kind(&identity.kind);
    validate_identity(identity, kind)?;

    let id = readonly_account_id(identity, kind);
    let current = current_identity(identity, kind, id.as_deref());
    let account = readonly_account_row(identity, kind, &id);
    let active_id = account
        .as_ref()
        .and_then(|row| row.get("id"))
        .cloned()
        .unwrap_or(Value::Null);
    let login_account = account
        .as_ref()
        .filter(|row| row["kind"] == "chatgpt")
        .map(|row| {
            let mut login = row.clone();
            // The overview keys quota by accountKey. The row ID intentionally
            // survives model changes, but cached details must not.
            login["accountKey"] =
                json!(hex::encode(Sha256::digest(current.to_string().as_bytes())));
            login["details"] = json!({});
            login
        });
    let read_only_details = match kind {
        "chatgpt" => json!(["models", "usage"]),
        "signedOut" => json!([]),
        _ => json!(["models"]),
    };
    let accounts = account.map_or_else(|| json!([]), |row| json!([row]));

    Ok(json!({
        "readOnlySnapshot": true,
        "accounts": accounts,
        "activeId": active_id,
        "current": current,
        "canSwitch": false,
        "canManageDesktop": false,
        "readOnlyDetails": read_only_details,
        "managementRevision": active_id,
        "loginAccount": login_account
    }))
}

fn identity_kind(kind: &CodexIdentityKind) -> &'static str {
    match kind {
        CodexIdentityKind::Chatgpt => "chatgpt",
        CodexIdentityKind::Api => "api",
        CodexIdentityKind::External => "external",
        CodexIdentityKind::SignedOut => "signedOut",
    }
}

fn validate_identity(identity: &CodexIdentitySnapshot, kind: &str) -> Result<()> {
    if kind == "signedOut" {
        ensure!(
            identity.name.is_empty(),
            "Codex signed-out identity has a name"
        );
    } else {
        validate_text(&identity.name, 320, "Codex identity name")?;
    }
    validate_text(&identity.provider, 200, "Codex identity provider")?;
    for (value, limit, label) in [
        (identity.profile.as_deref(), 200, "Codex identity profile"),
        (identity.model.as_deref(), 200, "Codex identity model"),
    ] {
        if let Some(value) = value {
            validate_text(value, limit, label)?;
        }
    }
    if kind == "chatgpt" {
        for (value, limit, label) in [
            (identity.email.as_deref(), 320, "Codex identity email"),
            (
                identity.plan_type.as_deref(),
                64,
                "Codex identity plan type",
            ),
        ] {
            if let Some(value) = value {
                validate_text(value, limit, label)?;
            }
        }
    }
    Ok(())
}

fn validate_text(value: &str, max_chars: usize, label: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty()
            && value.chars().count() <= max_chars
            && !value.chars().any(char::is_control),
        "{label} is invalid"
    );
    Ok(())
}

fn readonly_account_id(identity: &CodexIdentitySnapshot, kind: &str) -> Option<String> {
    if kind == "signedOut" {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(b"codex-mobile-bridge:readonly-account:v1\0");
    for value in [
        kind,
        identity.profile.as_deref().unwrap_or_default(),
        identity.provider.as_str(),
        if kind == "chatgpt" {
            identity
                .email
                .as_deref()
                .filter(|email| !email.is_empty())
                .unwrap_or(identity.name.as_str())
        } else {
            ""
        },
    ] {
        digest.update(value.as_bytes());
        digest.update([0]);
    }
    if let Some(scope) = identity.workspace_fingerprint {
        digest.update(scope);
    }
    Some(format!("codex-readonly-{}", hex::encode(digest.finalize())))
}

fn current_identity(identity: &CodexIdentitySnapshot, kind: &str, id: Option<&str>) -> Value {
    let mut current = Map::from_iter([
        ("status".into(), json!(identity.status)),
        ("kind".into(), json!(kind)),
        ("name".into(), json!(identity.name)),
    ]);
    if let Some(id) = id {
        current.insert("id".into(), json!(id));
    }
    add_common_fields(&mut current, identity);
    if kind == "chatgpt" {
        add_optional(&mut current, "email", identity.email.as_deref());
        add_optional(&mut current, "planType", identity.plan_type.as_deref());
    }
    Value::Object(current)
}

fn readonly_account_row(
    identity: &CodexIdentitySnapshot,
    kind: &str,
    id: &Option<String>,
) -> Option<Value> {
    let id = id.as_deref()?;
    let mut row = Map::from_iter([
        ("id".into(), json!(id)),
        ("name".into(), json!(identity.name)),
        ("kind".into(), json!(kind)),
        ("readOnly".into(), json!(true)),
    ]);
    add_common_fields(&mut row, identity);
    if kind == "chatgpt" {
        add_optional(&mut row, "email", identity.email.as_deref());
        add_optional(&mut row, "planType", identity.plan_type.as_deref());
    }
    Some(Value::Object(row))
}

fn add_common_fields(target: &mut Map<String, Value>, identity: &CodexIdentitySnapshot) {
    add_optional(target, "profile", identity.profile.as_deref());
    target.insert("provider".into(), json!(identity.provider));
    add_optional(target, "model", identity.model.as_deref());
}

fn add_optional(target: &mut Map<String, Value>, name: &str, value: Option<&str>) {
    if let Some(value) = value {
        target.insert(name.into(), json!(value));
    }
}

pub fn codex_account_model_catalog_projection(
    mut snapshot: Value,
    id: &str,
    catalog: Value,
    updated_at: u64,
) -> Result<Value> {
    ensure!(
        valid_read_only_account_id(id) && snapshot["activeId"].as_str() == Some(id),
        "账号身份已变化，请刷新列表"
    );
    let models = catalog
        .get("models")
        .and_then(Value::as_array)
        .context("Codex 模型目录格式无效")?;
    let catalog_status = catalog.get("status").and_then(Value::as_str);
    let model_error = catalog.get("modelError").and_then(Value::as_str);
    let status = if catalog_status.is_none_or(|status| status == "ready") && model_error.is_none() {
        "ready"
    } else {
        "error"
    };
    let error = model_error.or_else(|| {
        catalog
            .get("reason")
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty())
    });
    let details = json!({
        "status":status,
        "models":models,
        "modelSource":catalog.get("modelSource").cloned().unwrap_or(Value::Null),
        "currentModel":catalog.get("currentModel").cloned().unwrap_or(Value::Null),
        "currentEffort":catalog.get("currentEffort").cloned().unwrap_or(Value::Null),
        "error":error,
        "cache":{"updatedAt":(status == "ready").then_some(updated_at),"identity":id}
    });
    let rows = snapshot
        .get_mut("accounts")
        .and_then(Value::as_array_mut)
        .context("账号快照缺少账号列表")?;
    let mut matched = false;
    for row in rows
        .iter_mut()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(id))
    {
        ensure!(
            row["readOnly"] == true,
            "拒绝向可写账号行写入 Rust 模型目录"
        );
        row["details"]["models"] = details.clone();
        matched = true;
    }
    ensure!(matched, "账号身份已变化，请刷新列表");
    if snapshot["loginAccount"]["id"].as_str() == Some(id) {
        snapshot["loginAccount"]["details"]["models"] = details;
    }
    Ok(snapshot)
}

pub fn valid_read_only_account_id(value: &str) -> bool {
    value.len() == 79
        && value.starts_with("codex-readonly-")
        && value[15..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub fn codex_account_usage_projection(
    quota: CodexQuotaSnapshot,
) -> Result<(String, Option<String>, Value)> {
    ensure!(quota.status == "ready", "Codex 额度响应无效");
    let verified = readonly_accounts_snapshot(&quota.identity)?;
    let id = verified["activeId"]
        .as_str()
        .filter(|_| verified["current"]["kind"] == "chatgpt")
        .context("当前身份不提供官方额度")?
        .to_owned();
    let model = verified["current"]["model"].as_str().map(str::to_owned);
    Ok((
        id,
        model,
        json!({
            "status":"ready",
            "checkedAt":quota.updated_at,
            "updatedAt":quota.updated_at,
            "accountKey":verified["loginAccount"]["accountKey"],
            "planType":verified["current"]["planType"],
            "limits":quota.limits
        }),
    ))
}

#[derive(Default)]
pub struct AccountUsageCache(tokio::sync::Mutex<Option<UsageEntry>>);

struct UsageEntry {
    home: std::path::PathBuf,
    scope: String,
    identity: Value,
    updated: std::time::Instant,
    usage: Value,
}

impl AccountUsageCache {
    pub async fn details(
        &self,
        home: &std::path::Path,
        scope: &str,
        mut snapshot: Value,
        id: &str,
        refresh: bool,
        fetch: impl Future<Output = Result<CodexQuotaSnapshot>>,
    ) -> Result<Value> {
        let login = &snapshot["loginAccount"];
        ensure!(
            login["id"] == id && snapshot["activeId"] == id,
            "账号身份已变化，请刷新列表"
        );
        ensure!(
            login["kind"] == "chatgpt" && login["readOnly"] == true,
            "当前身份不提供官方额度"
        );
        // Only the active identity can have a cache entry. A first visit can race the
        // overview widget, so hold the slot across the native read and recheck it.
        let mut cache = self.0.lock().await;
        if !refresh
            && let Some(entry) = cache.as_ref()
            && entry.home == home
            && entry.scope == scope
            && entry.identity == snapshot["current"]
            && entry.updated.elapsed().as_secs() < 300
        {
            snapshot["loginAccount"]["details"]["usage"] = entry.usage.clone();
            return Ok(snapshot);
        }
        let (quota_id, model, usage) = codex_account_usage_projection(fetch.await?)?;
        ensure!(
            quota_id == id
                && model.as_deref() == snapshot["current"]["model"].as_str()
                && usage["accountKey"] == login["accountKey"],
            "Codex 身份在读取额度期间发生变化"
        );
        *cache = Some(UsageEntry {
            home: home.to_path_buf(),
            scope: scope.to_owned(),
            identity: snapshot["current"].clone(),
            updated: std::time::Instant::now(),
            usage: usage.clone(),
        });
        snapshot["loginAccount"]["details"]["usage"] = usage;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(
        kind: CodexIdentityKind,
        name: &str,
        email: Option<&str>,
        plan_type: Option<&str>,
        profile: Option<&str>,
        provider: &str,
        model: Option<&str>,
    ) -> CodexIdentitySnapshot {
        CodexIdentitySnapshot {
            status: "ready".into(),
            kind,
            name: name.into(),
            email: email.map(str::to_owned),
            plan_type: plan_type.map(str::to_owned),
            workspace_fingerprint: None,
            profile: profile.map(str::to_owned),
            provider: provider.into(),
            model: model.map(str::to_owned),
        }
    }

    #[test]
    fn external_profile_is_one_stable_read_only_row() -> Result<()> {
        let identity = identity(
            CodexIdentityKind::External,
            "API · magpie",
            None,
            None,
            Some("magpie-work"),
            "magpie",
            Some("route/模型"),
        );
        let snapshot = readonly_accounts_snapshot(&identity)?;
        let row = &snapshot["accounts"][0];
        assert_eq!(snapshot["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(row["kind"], "external");
        assert_eq!(row["profile"], "magpie-work");
        assert_eq!(row["provider"], "magpie");
        assert_eq!(row["model"], "route/模型");
        assert_eq!(row["readOnly"], true);
        assert_eq!(snapshot["activeId"], row["id"]);
        assert_eq!(snapshot["current"]["id"], row["id"]);
        assert_eq!(snapshot["canSwitch"], false);
        assert_eq!(snapshot["canManageDesktop"], false);
        Ok(())
    }

    #[test]
    fn chatgpt_row_is_sanitized_and_model_changes_do_not_change_id() -> Result<()> {
        let first = identity(
            CodexIdentityKind::Chatgpt,
            "fixture@example.invalid",
            Some("fixture@example.invalid"),
            Some("plus"),
            Some("work"),
            "openai",
            Some("gpt-first"),
        );
        let second = CodexIdentitySnapshot {
            model: Some("gpt-second".into()),
            ..first.clone()
        };
        let first_snapshot = readonly_accounts_snapshot(&first)?;
        let second_snapshot = readonly_accounts_snapshot(&second)?;
        assert_eq!(first_snapshot["activeId"], second_snapshot["activeId"]);
        assert_ne!(
            first_snapshot["loginAccount"]["accountKey"],
            second_snapshot["loginAccount"]["accountKey"]
        );
        assert_eq!(
            first_snapshot["loginAccount"]["accountKey"]
                .as_str()
                .unwrap()
                .len(),
            64
        );
        assert_eq!(
            first_snapshot["accounts"][0]["email"],
            "fixture@example.invalid"
        );
        assert_eq!(first_snapshot["accounts"][0]["planType"], "plus");
        let serialized = serde_json::to_string(&first_snapshot)?;
        for secret in [
            "apiKey",
            "accessToken",
            "refreshToken",
            "baseUrl",
            "quota",
            "resetCredits",
        ] {
            assert!(!serialized.contains(secret), "found {secret}");
        }
        Ok(())
    }

    #[test]
    fn typed_model_catalog_without_transport_status_projects_as_ready() -> Result<()> {
        let snapshot = readonly_accounts_snapshot(&identity(
            CodexIdentityKind::External,
            "API · Magpie",
            None,
            None,
            Some("magpie"),
            "magpie",
            Some("route/模型"),
        ))?;
        let id = snapshot["activeId"]
            .as_str()
            .context("missing active identity")?
            .to_owned();
        // ModelCatalog has a typed success/error contract and no HTTP status field.
        let catalog = json!({
            "kind":"models",
            "models":[{"id":"route/模型","name":"Unicode route"}],
            "modelSource":"magpie",
            "currentModel":"route/模型",
            "currentEffort":null,
            "modelError":null,
            "fastMode":{"allowed":false}
        });
        let projected =
            codex_account_model_catalog_projection(snapshot.clone(), &id, catalog, 123456)?;
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["status"],
            "ready"
        );
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["models"][0]["id"],
            "route/模型"
        );
        assert_eq!(
            projected["accounts"][0]["details"]["models"]["cache"]["updatedAt"],
            123456
        );
        let invalid = codex_account_model_catalog_projection(
            snapshot,
            &id,
            json!({"status":"blocked","models":[],"reason":"catalog owner unavailable"}),
            123456,
        )?;
        assert_eq!(
            invalid["accounts"][0]["details"]["models"]["status"],
            "error"
        );
        assert_eq!(
            invalid["accounts"][0]["details"]["models"]["error"],
            "catalog owner unavailable"
        );
        assert!(invalid["accounts"][0]["details"]["models"]["cache"]["updatedAt"].is_null());
        Ok(())
    }

    #[test]
    fn signed_out_identity_has_no_account_row_or_active_id() -> Result<()> {
        let identity = identity(
            CodexIdentityKind::SignedOut,
            "",
            None,
            None,
            Some("work"),
            "openai",
            Some("gpt-fixture"),
        );
        let snapshot = readonly_accounts_snapshot(&identity)?;
        assert_eq!(snapshot["accounts"], json!([]));
        assert!(snapshot["activeId"].is_null());
        assert_eq!(snapshot["readOnlyDetails"], json!([]));
        assert_eq!(snapshot["current"]["kind"], "signedOut");
        assert!(!snapshot["current"].as_object().unwrap().contains_key("id"));
        Ok(())
    }

    #[test]
    fn external_profiles_never_publish_official_fields_or_recognize_forged_ids() -> Result<()> {
        let external = identity(
            CodexIdentityKind::External,
            "API",
            Some("private@test.invalid"),
            Some("plus"),
            None,
            "magpie",
            None,
        );
        let snapshot = readonly_accounts_snapshot(&external)?;
        assert!(snapshot["loginAccount"].is_null());
        assert!(snapshot["current"].get("email").is_none());
        assert!(snapshot["accounts"][0].get("planType").is_none());
        assert!(valid_read_only_account_id(
            snapshot["activeId"].as_str().unwrap()
        ));
        assert!(!valid_read_only_account_id(&format!(
            "codex-readonly-{}",
            "A".repeat(64)
        )));
        Ok(())
    }

    #[tokio::test]
    async fn usage_cache_is_bound_to_home_identity_and_model_and_never_serves_a_failed_refresh()
    -> Result<()> {
        let user = identity(
            CodexIdentityKind::Chatgpt,
            "fixture",
            None,
            Some("plus"),
            None,
            "openai",
            Some("first"),
        );
        let snapshot = readonly_accounts_snapshot(&user)?;
        let id = snapshot["activeId"].as_str().unwrap();
        let cache = AccountUsageCache::default();
        let home = std::path::Path::new("first-home");
        let quota = CodexQuotaSnapshot {
            status: "ready",
            identity: user.clone(),
            updated_at: 120,
            limits: vec![],
        };
        let first = cache
            .details(home, "login", snapshot.clone(), id, false, async {
                Ok(quota.clone())
            })
            .await?;
        assert_eq!(first["loginAccount"]["details"]["usage"]["checkedAt"], 120);
        assert_eq!(
            first["loginAccount"]["details"]["usage"]["accountKey"],
            snapshot["loginAccount"]["accountKey"]
        );
        let cached = cache
            .details(home, "login", snapshot.clone(), id, false, async {
                panic!("cache hit fetched quota")
            })
            .await?;
        assert_eq!(cached, first);
        let fail = || async { anyhow::bail!("simulated disconnect") };
        assert!(
            cache
                .details(home, "next-login", snapshot.clone(), id, false, fail())
                .await
                .is_err()
        );
        assert!(
            cache
                .details(home, "login", snapshot.clone(), id, true, fail())
                .await
                .is_err()
        );
        assert!(
            cache
                .details(
                    std::path::Path::new("other-home"),
                    "login",
                    snapshot.clone(),
                    id,
                    false,
                    fail()
                )
                .await
                .is_err()
        );
        let changed = readonly_accounts_snapshot(&CodexIdentitySnapshot {
            model: Some("next".into()),
            ..user
        })?;
        assert!(
            cache
                .details(home, "login", changed, id, false, async { Ok(quota) })
                .await
                .is_err()
        );
        assert!(
            cache
                .details(home, "login", snapshot.clone(), "wrong-id", true, async {
                    panic!("stale identity made a native call")
                })
                .await
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn invalid_identity_text_fails_closed() {
        let identity = identity(
            CodexIdentityKind::External,
            "API\nsecret",
            None,
            None,
            Some("magpie-work"),
            "magpie",
            Some("route/model"),
        );
        assert!(readonly_accounts_snapshot(&identity).is_err());
    }
}
