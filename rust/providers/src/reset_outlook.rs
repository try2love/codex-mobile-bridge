//! Public reset reports have no access to the account client or its credentials.
mod parse;
#[cfg(test)]
mod tests;

use reqwest::{Client, StatusCode, header, redirect::Policy};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use time::{OffsetDateTime, format_description::well_known::Rfc2822};
use tokio::task::JoinHandle;
use uuid::Uuid;

const CODEX_SOURCE: &str = "https://codex-reset.com/";
const GEMINI_SOURCE: &str = "https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge";
const FORECAST: &str = "https://codex-reset.com/api/forecast";
const POSTS: &str = "https://codex-reset.com/api/feed?locale=zh";
const GEMINI: &str = "https://gemini-resets.com/api/v1/status?locale=zh&ref=gh-codex-mobile-bridge";
const MAX_BYTES: usize = 256 * 1024;
const COOLDOWN: f64 = 60.0;
const INTERVAL: f64 = 1800.0;
const MAX_AGE: f64 = 5400.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Codex,
    Gemini,
}

#[derive(Clone, Copy)]
pub enum Check {
    Open,
    Refresh,
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn retry_at(header: Option<&str>, now: f64) -> f64 {
    let value = header.unwrap_or_default().trim();
    let until = match value.parse::<f64>() {
        Ok(seconds) if seconds.is_finite() => now + seconds,
        _ => OffsetDateTime::parse(value, &Rfc2822)
            .map(|t| t.unix_timestamp() as f64)
            .unwrap_or_default(),
    };
    until.max(now + INTERVAL)
}

async fn read(client: &Client, url: &'static str, retry: &mut f64) -> Option<(Value, Option<f64>)> {
    let mut response = client
        .get(url)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        *retry = retry_at(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()),
            now(),
        );
        return None;
    }
    if response.status() != StatusCode::OK
        || response
            .content_length()
            .is_some_and(|n| n > MAX_BYTES as u64)
    {
        return None;
    }
    let published = response
        .headers()
        .get("x-published-checked-at")
        .and_then(|v| v.to_str().ok())
        .and_then(parse::timestamp);
    let mut body = Vec::new();
    while let Some(bytes) = response.chunk().await.ok()? {
        if bytes.len() > MAX_BYTES - body.len() {
            return None;
        }
        body.extend_from_slice(&bytes);
    }
    Some((serde_json::from_slice(&body).ok()?, published))
}

async fn fetch(source: Source, retry: &mut f64) -> Option<Value> {
    let client = Client::builder()
        .user_agent("codex-mobile-bridge (+https://github.com/try2love/codex-mobile-bridge)")
        .redirect(Policy::none())
        .https_only(true)
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    if source == Source::Gemini {
        let (raw, _) = read(&client, GEMINI, retry).await?;
        return parse::gemini(&raw, now());
    }
    let (raw, published) = read(&client, FORECAST, retry).await?;
    let mut result = parse::codex(&raw, now())?;
    if let Some(at) = published.filter(|t| *t <= now() + 60.0) {
        result["publishedAt"] = json!(at);
    }
    // A failed optional lookup must keep the valid forecast and its labelled summary.
    if result["officialSignal"]["url"].is_string()
        && let Some((feed, _)) = read(&client, POSTS, retry).await
    {
        parse::add_codex_post(&mut result["officialSignal"], &feed, now());
    }
    Some(result)
}

struct Cache {
    instance: Uuid,
    request: u64,
    checking: bool,
    cooldown: f64,
    next: f64,
    retry: f64,
    finished: f64,
    changed: bool,
    value: Value,
}

impl Cache {
    fn new(source: Source) -> Self {
        let url = match source {
            Source::Codex => CODEX_SOURCE,
            Source::Gemini => GEMINI_SOURCE,
        };
        Self {
            instance: Uuid::new_v4(),
            request: 0,
            checking: false,
            cooldown: 0.0,
            next: 0.0,
            retry: 0.0,
            finished: 0.0,
            changed: false,
            value: json!({"source":url,"state":"idle"}),
        }
    }

    fn begin(&mut self, check: Check, now: f64) -> bool {
        if self.checking
            || now < self.cooldown
            || now < self.retry
            || (matches!(check, Check::Open) && now < self.next)
        {
            return false;
        }
        self.checking = true;
        self.request += 1;
        self.cooldown = now + COOLDOWN;
        self.next = now + INTERVAL;
        if self.value["updatedAt"].is_null() {
            self.value["state"] = json!("loading");
        }
        true
    }

    fn finish(&mut self, result: Option<Value>, retry: f64, now: f64) {
        self.checking = false;
        self.finished = now;
        self.retry = retry;
        if let Some(mut value) = result {
            self.changed = [
                "lastResetAt",
                "officialSignal",
                "probabilities",
                "confidence",
                "announcement",
            ]
            .iter()
            .any(|key| value[*key] != self.value[*key]);
            value["checkedAt"] = json!(now);
            self.value = value;
        } else {
            self.value["state"] = json!("error");
            self.changed = false;
            self.next = now + COOLDOWN;
        }
        self.next = self.next.max(retry);
    }

    fn snapshot(&self, now: f64) -> Value {
        let mut value = self.value.clone();
        value["refresh"] = json!({"instanceId":self.instance.simple().to_string(),"id":self.request,
            "checking":self.checking,"finishedAt":self.finished,"changed":self.changed,
            "cooldownUntil":self.cooldown,"retryAt":self.retry});
        if value["officialSignal"]["endsAt"]
            .as_f64()
            .is_some_and(|t| t <= now)
        {
            value["officialSignal"] = Value::Null;
        }
        if let Some(at) = value["publishedAt"]
            .as_f64()
            .or_else(|| value["updatedAt"].as_f64())
        {
            value["stale"] = json!(value["state"] == "error" || now - at > MAX_AGE);
        }
        value
    }
}

/// All listeners of the same gateway share one worker per source.
pub struct Feed {
    source: Source,
    cache: Arc<Mutex<Cache>>,
    worker: Option<JoinHandle<()>>,
}

impl Feed {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            cache: Arc::new(Mutex::new(Cache::new(source))),
            worker: None,
        }
    }

    pub fn snapshot(&mut self, check: Option<Check>) -> Value {
        let mut state = self.cache.lock().unwrap();
        if let Some(action) = check
            && state.begin(action, now())
        {
            let source = self.source;
            let cache = self.cache.clone();
            self.worker = Some(tokio::spawn(async move {
                let mut retry = 0.0;
                let result = fetch(source, &mut retry).await;
                cache.lock().unwrap().finish(result, retry, now());
            }));
        }
        state.snapshot(now())
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.abort();
        }
    }
}
