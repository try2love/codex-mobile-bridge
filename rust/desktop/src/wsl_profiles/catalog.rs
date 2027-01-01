use super::{
    ClientProfiles, RemoteAccess, WslAccountSummary, WslProfile, WslProfileOperation, WslProvider,
    check_profile,
};
use anyhow::{Context, Result, ensure};
use bridge_storage::WslModelCatalogRecord;
use bridge_transport::{WslCatalog, WslProfileProof};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::task::spawn_blocking;

const TTL: u64 = 12 * 60 * 60;

fn identity(proof: &WslProfileProof, entry: &str, id: &str, revision: &str) -> Result<String> {
    let snapshot = proof.accounts.as_ref().context("WSL 账号快照缺失")?;
    ensure!(
        snapshot.revision == revision,
        "WSL 账号内容已变化，请刷新后再查看模型"
    );
    let digest = snapshot
        .rows
        .iter()
        .find_map(|row| match row {
            WslAccountSummary::Api {
                id: row_id,
                model_identity,
                base_url: Some(_),
                ..
            } if row_id == id => Some(model_identity),
            _ => None,
        })
        .context("WSL API 账号已变化，请刷新账号列表")?;
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "WSL 模型身份无效"
    );
    let key = serde_json::to_vec(&(proof.provider, entry, id, revision, digest))?;
    Ok(hex::encode(Sha256::digest(key)))
}

fn response(
    provider: WslProvider,
    entry: &str,
    revision: &str,
    record: Option<WslModelCatalogRecord>,
    failed: bool,
) -> Value {
    let mut result =
        json!({"provider":provider,"entry":entry,"storeRevision":revision,"models":[]});
    if let Some(record) = record {
        result["cache"] =
            json!({"updatedAt":record.updated_at,"state":if failed {"stale"} else {"fresh"}});
        result["models"] = Value::Array(record.models.into_iter().map(|model|
            json!({"id":model.id,"name":model.name,"efforts":model.efforts,"defaultEffort":model.default_effort})
        ).collect());
    }
    if failed {
        result["modelError"] = json!("模型目录读取失败，请检查 API 权限、网络或手动填写模型 ID");
    }
    result
}

pub(super) async fn load(
    profiles: ClientProfiles,
    remote: &RemoteAccess,
    provider: WslProvider,
    profile: WslProfile,
    id: String,
    revision: String,
    refresh: bool,
) -> Result<Value> {
    ensure!(
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "WSL 模型账号无效"
    );
    let current = remote
        .wsl_profile(provider, &profile, WslProfileOperation::List, false)
        .await?
        .context("WSL 发行版未运行")?;
    let key = identity(&current, &profile.id, &id, &revision)?;
    let local = profiles.clone();
    let target = profile.clone();
    let read_key = key.clone();
    let cached = spawn_blocking(move || -> Result<_> {
        check_profile(&local, provider, &target, &current)?;
        Ok(local
            .directory
            .read_wsl_model_catalog(&read_key)
            .ok()
            .flatten())
    })
    .await??;
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    if !refresh
        && cached.as_ref().is_some_and(|row| {
            started
                .checked_sub(row.updated_at)
                .is_some_and(|age| age < TTL)
        })
    {
        return Ok(response(provider, &profile.id, &revision, cached, false));
    }
    let query = WslProfileOperation::Models {
        id: id.clone(),
        expected_revision: revision.clone(),
        refresh,
    };
    let mut fresh = match remote.wsl_profile(provider, &profile, query, false).await {
        Ok(Some(proof)) => proof,
        Ok(None) => anyhow::bail!("WSL 发行版已停止，请刷新账号列表"),
        Err(_) => remote
            .wsl_profile(provider, &profile, WslProfileOperation::List, false)
            .await?
            .context("WSL 发行版未运行")?,
    };
    spawn_blocking(move || {
        check_profile(&profiles, provider, &profile, &fresh)?;
        ensure!(
            identity(&fresh, &profile.id, &id, &revision)? == key,
            "模型接入已变化，请刷新账号列表"
        );
        let accounts = fresh.accounts.as_mut().context("WSL 模型结果缺失")?;
        match accounts.catalog.take() {
            Some(WslCatalog::Changed) => anyhow::bail!("模型接入已变化，请刷新账号列表"),
            Some(WslCatalog::Ready(models)) => {
                ensure!(
                    !models.is_empty() && models.len() <= 10000,
                    "无效的 WSL 模型目录"
                );
                let record = WslModelCatalogRecord {
                    identity: key,
                    updated_at: started,
                    models,
                };
                let persisted = profiles
                    .directory
                    .save_wsl_model_catalog(record.clone())
                    .is_ok();
                let mut result = response(provider, &profile.id, &revision, Some(record), false);
                if !persisted {
                    result["cache"] = Value::Null;
                }
                Ok(result)
            }
            Some(WslCatalog::Unavailable) | None => {
                Ok(response(provider, &profile.id, &revision, cached, true))
            }
        }
    })
    .await?
}
