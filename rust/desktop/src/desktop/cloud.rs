//! Existing desktop accounts support status and expiry checks without running a gateway.
use super::Console;
use anyhow::{Result, ensure};
use bridge_storage::cloud::{self, Entitlement, ExpiryCheck};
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
        return spawn_blocking(move || cloud::status(&root))
            .await?
            .map_err(|_| anyhow::anyhow!("invalid_local_configuration"));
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
    let mut reply = request.send().await?;
    ensure!(reply.status() == StatusCode::OK, "云账号请求未确认");
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = reply.chunk().await? {
        ensure!(chunk.len() <= 64 * 1024 - bytes.len(), "云服务回执过大");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn refresh(expiry: Arc<ExpiryCheck>, manual: bool) -> Result<Entitlement> {
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(10))
        .build()?;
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
    let request = client
        .get(format!("{origin}/v1/account/entitlement"))
        .bearer_auth(session.access()?);
    let bytes = response(request).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_storage::Directory;
    use sha2::{Digest, Sha256};
    use uuid::Uuid;

    #[tokio::test]
    async fn dispatcher_binds_status_to_the_active_directory_and_rejects_gateway_writes()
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
}
