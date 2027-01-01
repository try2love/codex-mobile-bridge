//! Existing desktop accounts support status and expiry checks without running a gateway.
use super::Console;
use anyhow::{Result, ensure};
use bridge_storage::cloud::{Entitlement, ExpiryCheck};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::task::spawn_blocking;
use zeroize::Zeroizing;
mod account;
#[cfg(all(test, windows))]
mod network_tests;
#[cfg(test)]
tokio::task_local! { static TEST_CLIENT: Client; }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    action: String,
    #[serde(rename = "dataDir")]
    data_dir: String,
    profile_id: String,
    connection_generation: u64,
    manual: bool,
}

pub(super) async fn action(console: &Console, action: &str, value: Value) -> Result<Value> {
    let directory = console.directory.root();
    let root = console
        .legacy_data_dir
        .as_deref()
        .unwrap_or(directory)
        .to_owned();
    if action == "cloudStatus" {
        ensure!(
            value
                .as_str()
                .is_some_and(|dir| Path::new(dir) == directory),
            "资料目录已变化，请刷新后重试"
        );
        return super::gateway::cloud_status(console)
            .await
            .map_err(|_| anyhow::anyhow!("invalid_local_configuration"));
    }
    ensure!(
        value["dataDir"]
            .as_str()
            .is_some_and(|dir| Path::new(dir) == directory),
        "资料目录已变化，请刷新后重试"
    );
    if value["action"] != "entitlement" {
        return account::action(console, root, value).await;
    }
    let check: Check =
        serde_json::from_value(value).map_err(|_| anyhow::anyhow!("无效的云账号请求"))?;
    ensure!(
        check.action == "entitlement" && Path::new(&check.data_dir) == directory,
        "无效的云账号请求"
    );
    let account = check.profile_id.clone();
    let expiry =
        spawn_blocking(move || ExpiryCheck::open(root, account, check.connection_generation))
            .await?
            .map_err(|_| anyhow::anyhow!("service_status_unavailable"))?;
    let result = refresh(Arc::clone(&expiry), check.manual).await;
    let entitlement = spawn_blocking(move || expiry.finish(result))
        .await?
        .map_err(|_| anyhow::anyhow!("service_status_unavailable"))?;
    let mut receipt = serde_json::to_value(entitlement)?;
    receipt["profile_id"] = json!(check.profile_id);
    receipt["connection_generation"] = json!(check.connection_generation);
    Ok(receipt)
}

async fn response(request: RequestBuilder) -> Result<Zeroizing<Vec<u8>>> {
    let mut reply = request
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("network_or_certificate_error"))?;
    let status = reply.status();
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = reply.chunk().await? {
        ensure!(chunk.len() <= 64 * 1024 - bytes.len(), "云服务回执过大");
        bytes.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let message = match value["error"].as_str().unwrap_or_default() {
            "invalid_credentials" => "invalid_credentials",
            "rate_limited" => "rate_limited",
            "registration_disabled" => "registration_disabled",
            "invalid_registration_token" => "invalid_registration_token",
            "invalid_verification_code" => "invalid_verification_code",
            "invalid_password" => "invalid_password",
            "invalid_redemption" => "invalid_redemption",
            "redemption_batch_already_used" => "redemption_batch_already_used",
            _ if status.is_redirection() => "redirect_forbidden",
            _ if status == StatusCode::UNAUTHORIZED => "login_required",
            _ => "云账号请求未确认，请刷新状态后核对",
        };
        anyhow::bail!(message);
    }
    Ok(bytes)
}
fn client() -> Result<Client> {
    #[cfg(test)]
    if let Ok(client) = TEST_CLIENT.try_with(Clone::clone) {
        return Ok(client);
    }
    Ok(Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(10))
        .build()?)
}

async fn refresh(expiry: Arc<ExpiryCheck>, manual: bool) -> Result<Entitlement> {
    let client = client()?;
    let session = authorized(expiry, manual).await?;
    let request = client
        .get(format!("{}/v1/account/entitlement", session.origin()))
        .bearer_auth(session.access()?);
    let bytes = response(request).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
async fn authorized(
    expiry: Arc<ExpiryCheck>,
    manual: bool,
) -> Result<bridge_storage::cloud::Session> {
    let client = client()?;
    let (mut session, body) = spawn_blocking(move || -> Result<_> {
        let mut session = expiry.session()?;
        let body = session.begin_refresh(manual)?;
        Ok((session, body))
    })
    .await??;
    let origin = session.origin().to_owned();
    if let Some(mut body) = body {
        let started = SystemTime::now();
        let request = client
            .post(format!("{origin}/v1/auth/refresh"))
            .header("content-type", "application/json")
            .body(std::mem::take(&mut *body));
        let reply = response(request).await?;
        session = spawn_blocking(move || -> Result<_> {
            session.finish_refresh(&reply, started)?;
            Ok(session)
        })
        .await??;
    }
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_storage::Directory;
    use sha2::{Digest, Sha256};
    use uuid::Uuid;

    #[tokio::test]
    async fn dispatcher_binds_status_to_the_active_directory_and_rejects_incomplete_writes()
    -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path();
        let directory = Directory::open(root.join("desktop"))?;
        let data_dir = directory.root().to_owned();
        let mut console = Console::new(directory, root.join("codex"))?;
        let source = root.join("existing");
        std::fs::create_dir(&source)?;
        console.set_legacy_data_dir(Some(source.clone()));
        let origin = "https://relay.example.test";
        let account = Uuid::new_v4();
        let id = hex::encode(Sha256::digest(format!("{origin}\0{account}")));
        let config = json!({"origin":origin,"login":"fixture", "enabled":true,
            "account_id":account,"gateway_id":Uuid::new_v4()});
        let registry = json!({"version":1,"generation":4,"profiles":{&id:{"config":config,
            "connection_enabled":false,"connection_generation":4}}});
        let file = source.join("cloud-profiles.json");
        std::fs::write(&file, registry.to_string())?;
        let result = console.action("cloudStatus", json!(data_dir)).await?;
        assert_eq!(result["profiles"][0]["runtime"]["state"], "disabled");
        assert_eq!(result["profiles"][0]["profile_id"], id);
        assert!(console.action("cloudStatus", json!(source)).await.is_err());
        let mut check = json!({"dataDir":data_dir,"action":"entitlement","profile_id":id,
            "connection_generation":3,"manual":false});
        assert!(console.action("cloud", check.clone()).await.is_err());
        check["connection_generation"] = json!(4);
        check["origin"] = json!("https://other.example.test");
        assert!(console.action("cloud", check.clone()).await.is_err());
        check.as_object_mut().unwrap().remove("origin");
        for action in [
            "login",
            "set-enabled",
            "redeem",
            "logout",
            "web-access",
            "devices",
        ] {
            check["action"] = json!(action);
            assert!(console.action("cloud", check.clone()).await.is_err());
        }
        assert_eq!(std::fs::read_to_string(file)?, registry.to_string());
        Ok(())
    }

    #[tokio::test]
    async fn account_switches_are_generation_bound_and_web_storage_failure_stays_denied()
    -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let root = temporary.path();
        let directory = Directory::open(root.join("desktop"))?;
        let data_dir = directory.root().to_owned();
        let console = Console::new(directory, root.join("codex"))?;
        let origin = "https://relay.example.test";
        let account = Uuid::new_v4();
        let gateway = Uuid::new_v4();
        let id = hex::encode(Sha256::digest(format!("{origin}\0{account}")));
        let config = json!({"origin":origin,"login":"fixture","enabled":true,"account_id":account,"gateway_id":gateway});
        std::fs::write(
            data_dir.join("cloud-profiles.json"),
            json!({"version":1,"generation":4,
            "profiles":{&id:{"config":config,"connection_enabled":true,"connection_generation":4}}})
            .to_string(),
        )?;
        let request = |action: &str, generation: u64| json!({"action":action,"dataDir":data_dir,"profile_id":id,"connection_generation":generation});
        let mut stale = request("set-enabled", 3);
        stale["enabled"] = json!(false);
        assert!(console.action("cloud", stale).await.is_err());
        let mut disable = request("set-enabled", 4);
        disable["enabled"] = json!(false);
        let disabled = console.action("cloud", disable.clone()).await?;
        assert_eq!(disabled["enabled"], false);
        assert_eq!(disabled["connection_generation"], 5);
        assert_eq!(disabled["profiles_generation"], 5);
        assert!(console.action("cloud", disable).await.is_err());
        let mut web = request("web-access", 5);
        web["origin"] = json!(origin);
        web["account_id"] = json!(account);
        web["gateway_id"] = json!(gateway);
        web["allowed"] = json!(true);
        web["expected_revision"] = json!(0);
        assert_eq!(
            console.action("cloud", web.clone()).await?["web_access"]["allowed"],
            true
        );
        assert!(console.action("cloud", web.clone()).await.is_err());
        let file = data_dir.join("cloud-web-access.json");
        std::fs::remove_file(&file)?;
        std::fs::create_dir(&file)?;
        web["allowed"] = json!(false);
        assert!(console.action("cloud", web).await.is_err());
        std::fs::remove_dir(&file)?;
        std::fs::write(
            &file,
            json!({format!("{id}:{gateway}"):{"allowed":true,"revision":1}}).to_string(),
        )?;
        let denied = console.action("cloud", request("status", 5)).await?;
        assert_eq!(denied["web_access"]["allowed"], false);
        assert_eq!(denied["web_access"]["error"], "web_access_storage_error");
        let other = root.join("other");
        let mut replaced = request("status", 5);
        replaced["dataDir"] = json!(other);
        assert!(console.action("cloud", replaced).await.is_err());
        Ok(())
    }
}
