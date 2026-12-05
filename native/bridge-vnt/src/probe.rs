use crate::{MOBILE_SERVICE, Settings};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use std::time::Duration;
use vnt_core::{
    connection_id::ConnectionId,
    context::config::{ProbeControl, ProbeDecision},
};

pub const PROBE_POLICY: &str = "bridge-probe-backoff-v1";

pub enum ProbeRole {
    Initiator(reqwest::Client),
    Responder,
}

pub(crate) fn control(settings: &Settings, role: ProbeRole) -> Result<ProbeControl> {
    settings.validate()?;
    ensure!(
        settings.service == MOBILE_SERVICE,
        "probing requires a mobile scope"
    );
    let peer = settings.peer.parse::<ConnectionId>()?.transport_key();
    match role {
        ProbeRole::Responder if settings.role == "gateway" => Ok(ProbeControl::respond(peer)),
        ProbeRole::Initiator(client) if settings.role == "mobile" => {
            let binding = uuid::Uuid::parse_str(&settings.scope_id)?;
            let mut url = url::Url::parse(&settings.server)?;
            url.set_scheme("https")
                .map_err(|()| anyhow::anyhow!("invalid probe origin"))?;
            url.set_path(&format!("/v1/transport/mobile/{binding}/probe"));
            let token = settings.credential.clone();
            let generation = settings.generation;
            Ok(ProbeControl::initiate(peer, move || {
                let request = client
                    .post(url.clone())
                    .bearer_auth(&token)
                    .json(&serde_json::json!({"generation":generation,"policy":PROBE_POLICY}))
                    .timeout(Duration::from_secs(5));
                Box::pin(async move {
                    reserve(request).await.unwrap_or(ProbeDecision {
                        allowed: false,
                        retry_after: Duration::from_secs(60),
                    })
                })
            }))
        }
        _ => bail!("invalid probe role"),
    }
}

#[derive(Deserialize)]
struct Grant {
    allowed: bool,
    retry_after_seconds: u64,
}

async fn reserve(request: reqwest::RequestBuilder) -> Result<ProbeDecision> {
    let mut response = request.send().await?.error_for_status()?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "invalid probe response"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(body.len() + chunk.len() <= 512, "invalid probe response");
        body.extend_from_slice(&chunk);
    }
    let grant: Grant = serde_json::from_slice(&body)?;
    ensure!(
        (1..=3600).contains(&grant.retry_after_seconds),
        "invalid probe delay"
    );
    Ok(ProbeDecision {
        allowed: grant.allowed,
        retry_after: Duration::from_secs(grant.retry_after_seconds),
    })
}
