//! The native confirmation owns the transfer. Reuse the app's authenticated
//! loopback, including channel selection. Never take an origin or a path from JS.
use super::{BASES, catalog, transfer, valid_id};
use crate::transport::Transport;
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, sync::{Mutex, atomic::Ordering}, time::{Duration, Instant}};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    grant: String,
    channel: String,
    csrf: String,
    source: Option<Source>,
    retry: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    ticket: String,
    id: usize,
}

struct Active {
    token: String,
    stop: CancellationToken,
    snapshot: Value,
}
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

pub(super) fn progress() -> Value {
    let active = ACTIVE.lock().unwrap();
    let Some(job) = &*active else { return json!({}); };
    let mut value = job.snapshot.clone();
    if value["phase"] == "direct" {
        value["received"] = json!(catalog::DOWNLOADED.load(Ordering::Relaxed));
    }
    value
}

pub(super) fn cancel(token: &str) {
    if let Some(job) = ACTIVE.lock().unwrap().as_ref().filter(|p| p.token == token) {
        job.stop.cancel();
    }
}

fn report(phase: &str, base: &str, received: usize, total: usize) {
    if let Some(job) = ACTIVE.lock().unwrap().as_mut() {
        job.snapshot = json!({"phase":phase, "base":base, "received":received, "total":total});
    }
}

struct Lease(String);
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = transfer::discard(&self.0);
        ACTIVE.lock().unwrap().take();
    }
}

struct Gateway {
    client: reqwest::Client,
    origin: String,
    closed: CancellationToken,
    options: Options,
}

impl Gateway {
    async fn connect(options: Options) -> Result<Self> {
        ensure!(valid_id(&options.grant) && options.csrf.len() <= 256 && options.channel.len() <= 80);
        let (origin, closed) = match crate::direct::voice_view(&options.grant).await {
            Some(view) => view,
            None => crate::web::voice_view(&options.grant).await.ok_or_else(|| anyhow::anyhow!("interrupted"))?,
        };
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-cmb-cloud-view", options.grant.parse()?);
        headers.insert("x-csrf-token", options.csrf.parse()?);
        if !options.channel.is_empty() { headers.insert("x-cmb-channel", options.channel.parse()?); }
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
            .default_headers(headers).timeout(Duration::from_secs(20)).build()?;
        Ok(Self {client, origin, closed, options})
    }

    async fn read(&self, base: &str, offset: usize, retry: bool) -> Result<Value> {
        let (path, body) = if base == "reference" {
            let source = self.options.source.as_ref().ok_or_else(|| anyhow::anyhow!("missing"))?;
            ("/api/mobile/voice-source", json!({"ticket":source.ticket,"id":source.id,"sample":false,"offset":offset}))
        } else {
            let mut body = json!({"base":base,"offset":offset});
            if retry { body["retry"] = json!(true); }
            ("/api/mobile/voice-pack", body)
        };
        let response = self.client.post(format!("{}{path}", self.origin)).json(&body).send().await?;
        match response.status().as_u16() {
            200 => Ok(serde_json::from_slice(&Transport::bounded_bytes(response, 525_000).await?)?),
            401 | 403 => Ok(json!({"state":"auth"})),
            400 if retry => Ok(json!({"state":"retry"})),
            400 | 404 => Ok(json!({"state":"failed"})),
            _ => bail!("interrupted"),
        }
    }

    async fn part(&self, base: &str, offset: usize, total: usize) -> Result<Option<Value>> {
        let reference = base == "reference";
        let mut retry = !reference && offset == 0 && self.options.retry;
        let (mut received, mut changed, mut failures) = (0, Instant::now(), 0);
        loop {
            let response = self.read(base, offset, retry).await.unwrap_or_default();
            retry = false;
            let delay = match response["state"].as_str() {
                Some("ready") => return Ok(Some(response)),
                Some("auth") => bail!("auth"),
                Some("expired") => bail!("catalog"),
                Some("limited") => bail!("limited"),
                Some("missing") => bail!("missing"),
                Some("retry") if !reference && offset == 0 && failures == 0 => {
                    failures += 1;
                    continue;
                }
                Some("preparing") if !reference && offset == 0 => {
                    let bytes = response["downloaded"].as_u64().unwrap_or(0) as usize;
                    if received != bytes { received = bytes; changed = Instant::now(); }
                    if changed.elapsed() > Duration::from_secs(70) { break; }
                    report("gateway",base,bytes,total);
                    failures = 0;
                    800
                }
                Some("failed") if !reference && offset == 0 => break,
                _ => {
                    failures += 1;
                    if failures > 8 { break; }
                    report("retrying",base,offset,total);
                    500 * (1 << failures.min(4))
                }
            };
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        ensure!(!reference && offset == 0, "interrupted");
        Ok(None)
    }
}

pub(super) fn run(root: &Path, token: String, requested: String, raw: &str) -> Result<Value> {
    let options: Options = serde_json::from_str(raw)?;
    ensure!((requested == "reference") == options.source.is_some());
    ensure!(options.source.as_ref().is_none_or(|s| valid_id(&s.ticket)));
    let stop = CancellationToken::new();
    let runtime = crate::RUNTIME.get().ok_or_else(|| anyhow::anyhow!("interrupted"))?;
    let gateway = runtime.block_on(Gateway::connect(options))?;
    let mut state = {
        let mut active = ACTIVE.lock().unwrap();
        ensure!(active.is_none(), "busy");
        let state = transfer::begin(root, token.clone(), requested, true)?;
        *active = Some(Active {token:token.clone(), stop:stop.clone(), snapshot:json!({"phase":"gateway"})});
        state
    };
    let _lease = Lease(token.clone());
    let mut base = String::new();
    let mut size = 0;
    // File checks, extraction and model validation stay on the native worker,
    // outside the transport runtime, even during device-side fallback.
    while state["state"] == "transfer" {
        if let Some(id) = state["base"].as_str() {
            base = id.to_owned();
            size = BASES.get(id).map_or(0, |b| b.bytes());
            report(if id == "reference" { "reference" } else { "gateway" }, id, 0, size);
        }
        let offset = state["offset"].as_u64().unwrap() as usize;
        let result = runtime.block_on(async {
            tokio::select! {
                biased;
                _ = stop.cancelled() => bail!("cancelled"),
                _ = gateway.closed.cancelled() => bail!("interrupted"),
                part = gateway.part(&base,offset,size) => part,
            }
        })?;
        if let Some(mut part) = result {
            ensure!(part["offset"].as_u64() == Some(offset as u64), "mismatch");
            size = part["size"].as_u64().unwrap_or_default() as usize;
            let Value::String(data) = part["data"].take() else { bail!("mismatch"); };
            let next = (offset + transfer::BLOCK).min(size);
            let phase = if next == size { "verify" } else if base == "reference" { "reference" } else { "device" };
            report(phase,&base,next,size);
            state = transfer::chunk(root,&token,offset,size,data)?;
        } else {
            report("direct",&base,0,size);
            state = transfer::step(root,token.clone(),r#"{"direct":true}"#)?;
        }
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_route_accepts_only_a_registered_view_and_a_source_selection() {
        let base = json!({"grant":"a".repeat(32),"channel":"wifi","csrf":"test","retry":false});
        let mut options = base.clone();
        options["url"] = json!("https://example.invalid");
        assert!(serde_json::from_value::<Options>(options).is_err());
        let mut source = base.clone();
        source["source"] = json!({"ticket":"b".repeat(32),"id":0,"path":"/tmp/example"});
        assert!(serde_json::from_value::<Options>(source).is_err());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let parsed = serde_json::from_value::<Options>(base).unwrap();
        assert!(rt.block_on(Gateway::connect(parsed)).is_err());
    }
}
