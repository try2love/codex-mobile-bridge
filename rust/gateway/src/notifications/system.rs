//! Gateway-owned sources. The delivery ledger contains neither URLs nor IPs.
use super::{bounded_response, data_dir, enqueue};
use crate::{api::Shared, auth::BlockNotice};
use bridge_providers::notifications::{address_message, channels, read_json, settings, write_json};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, net::SocketAddr, time::Duration};
use uuid::Uuid;

pub(crate) const ADDRESS_HOST: &str = "gateway:address";
pub(crate) const SECURITY_HOST: &str = "gateway:security";

#[derive(Default)]
pub(crate) struct Sources {
    urls: Vec<String>,
    muted: std::sync::Mutex<BTreeSet<Uuid>>,
}
impl Sources {
    /// Only the sockets actually owned by this gateway supply reachable links.
    pub(crate) fn new(addresses: Vec<SocketAddr>) -> Self {
        let urls = addresses
            .into_iter()
            .filter(|address| !address.ip().is_loopback())
            .map(crate::lan::origin)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Self {
            urls,
            muted: Default::default(),
        }
    }
}
pub(crate) fn is_host(host: &str) -> bool {
    matches!(host, ADDRESS_HOST | SECURITY_HOST)
}

/// Repeated sources must retain their receipts while still active, even when
/// chat history reaches the ledger cap; otherwise each scan resends the oldest.
pub(super) fn prune_history(
    service: &Shared,
    records: &mut Map<String, Value>,
) -> Result<(), String> {
    let blocks: BTreeSet<_> = service
        .auth
        .notification_blocks()?
        .iter()
        .map(|block| block.id.to_string())
        .collect();
    let targets: BTreeSet<_> = settings(data_dir(service))
        .and_then(|config| channels(&config))
        .map_err(|_| "通知配置暂不可用")?
        .into_values()
        .collect();
    let instance = service.instance.to_string();
    let keep = |value: &Value| {
        targets.contains(value["target"].as_str().unwrap_or_default())
            && match value["host"].as_str() {
                Some(SECURITY_HOST) => blocks.contains(value["event"].as_str().unwrap_or_default()),
                Some(ADDRESS_HOST) => value["event"] == instance,
                _ => false,
            }
    };
    let (mut current, mut history): (Vec<_>, Vec<_>) = std::mem::take(records)
        .into_iter()
        .partition(|(_, value)| keep(value));
    history.sort_by(|left, right| {
        left.1["time"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&right.1["time"].as_f64().unwrap_or_default())
    });
    current.extend(history.into_iter().rev().take(4000));
    *records = current.into_iter().collect();
    Ok(())
}

#[derive(Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Muted {
    blocks: BTreeSet<Uuid>,
}
async fn muted_blocks(
    service: &Shared,
    blocks: &[BlockNotice],
    enabled: bool,
) -> Result<BTreeSet<Uuid>, String> {
    let _guard = service.notification_lock.lock().await;
    let active: BTreeSet<_> = blocks.iter().map(|block| block.id).collect();
    // Keep observed consent revocations in memory even if the disk is full or
    // damaged. Re-enabling cannot erase a revocation whose save was retried.
    let mut observed = service
        .system_notifications
        .muted
        .lock()
        .map_err(|_| "系统通知状态暂不可用")?;
    observed.retain(|id| active.contains(id));
    if !enabled {
        observed.extend(&active);
    }
    let path = data_dir(service).join("notification-system-state.json");
    let prior = read_json(&path, json!({"blocks":[]})).map_err(|_| "系统通知状态暂不可用")?;
    let prior: Muted = serde_json::from_value(prior).map_err(|_| "系统通知状态格式无效")?;
    if prior.blocks.len() > 256 || prior.blocks.iter().any(Uuid::is_nil) {
        return Err("系统通知状态格式无效".into());
    }
    let next = Muted {
        blocks: prior
            .blocks
            .intersection(&active)
            .copied()
            .chain(observed.iter().copied())
            .collect(),
    };
    *observed = next.blocks.clone();
    if prior != next {
        let value = serde_json::to_value(&next).map_err(|_| "系统通知状态格式无效")?;
        write_json(&path, &value).map_err(|_| "无法保存系统通知状态")?;
    }
    Ok(next.blocks)
}

async fn ready(service: &Shared) -> bool {
    if service.shutdown.is_cancelled() || !service.local_management {
        return false;
    }
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(1))
        .build()
    else {
        return false;
    };
    let Ok(response) = client
        .get(format!("{}/api/health", service.origin))
        .send()
        .await
    else {
        return false;
    };
    if !response.status().is_success() {
        return false;
    }
    let Ok(bytes) = bounded_response(response).await else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    !service.shutdown.is_cancelled()
        && value["service"] == "codex-mobile-bridge"
        && value["instanceId"] == service.instance.to_string()
}

pub(crate) async fn poll(service: &Shared) {
    if service.shutdown.is_cancelled() {
        return;
    }
    let Ok(config) = settings(data_dir(service)) else {
        return;
    };
    let Ok(targets) = channels(&config) else {
        return;
    };
    let security_enabled = config["securityEnabled"] == true;
    if let Ok(blocks) = service.auth.notification_blocks()
        && let Ok(muted) = muted_blocks(service, &blocks, security_enabled).await
        && security_enabled
        && !targets.is_empty()
    {
        for block in blocks {
            if !muted.contains(&block.id) && !block.id.is_nil() {
                enqueue(
                    service,
                    SECURITY_HOST,
                    "global",
                    &block.id.to_string(),
                    "ip_blocked",
                    None,
                    targets.clone(),
                )
                .await;
            }
        }
    }
    if config["addressEnabled"] == true
        && !service.system_notifications.urls.is_empty()
        && !targets.is_empty()
        && ready(service).await
    {
        enqueue(
            service,
            ADDRESS_HOST,
            "global",
            &service.instance.to_string(),
            "started",
            None,
            targets,
        )
        .await;
    }
}

pub(crate) async fn worker(service: Shared) {
    loop {
        poll(&service).await;
        tokio::select! {
            _ = service.shutdown.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(3)) => {},
        }
    }
}
pub(super) struct Notice {
    pub title: String,
    pub body: String,
    pub event: &'static str,
    pub host: String,
    pub count: usize,
    pub click: String,
}
pub(super) async fn prepare(
    service: &Shared,
    record: &Value,
    config: &Value,
) -> Result<Option<Notice>, String> {
    if service.shutdown.is_cancelled() {
        return Ok(None);
    }
    let host = config["addressName"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or("Codex Mobile Bridge")
        .to_owned();
    match record["host"].as_str() {
        Some(ADDRESS_HOST) => {
            let urls = &service.system_notifications.urls;
            if config["addressEnabled"] != true
                || record["event"] != service.instance.to_string()
                || record["kind"] != "started"
                || urls.is_empty()
            {
                return Ok(None);
            }
            if !ready(service).await {
                return Err("网关运行状态暂不可用".into());
            }
            let (title, body) = address_message(config, urls, true, false);
            Ok(Some(Notice {
                title,
                body,
                event: "gateway.started",
                host,
                count: urls.len(),
                click: urls[0].clone(),
            }))
        }
        Some(SECURITY_HOST) if record["kind"] == "ip_blocked" => {
            let enabled = config["securityEnabled"] == true;
            let blocks = service.auth.notification_blocks()?;
            let muted = muted_blocks(service, &blocks, enabled).await?;
            let block = blocks
                .into_iter()
                .find(|block| !block.id.is_nil() && record["event"] == block.id.to_string());
            let Some(block) = block.filter(|block| enabled && !muted.contains(&block.id)) else {
                return Ok(None);
            };
            Ok(Some(Notice {
                title: "Codex Mobile Bridge · IP 已自动封禁".into(),
                body: format!(
                    "{host}：IP {} 连续输错密码 {} 次，已加入黑名单。\n关联登录已撤销。请在网关的登录设备管理中查看或解除。",
                    block.ip, block.attempts
                ),
                event: "security.ip_blocked",
                host,
                count: block.attempts as usize,
                click: String::new(),
            }))
        }
        _ => Ok(None),
    }
}
