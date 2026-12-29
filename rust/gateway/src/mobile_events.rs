use crate::{api::Shared, auth::RequestClient, notifications::NotificationPolicies};
use axum::{
    Json,
    extract::{Extension, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_providers::notifications::{desktop_client, desktop_provider, settings, write_json};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, atomic::Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::watch, time::Instant};
use uuid::Uuid;

const LIMIT: usize = 200;
const MAX_AFTER: u64 = 1_000_000_000_000;
const PROVIDERS: [&str; 5] = ["codex", "claude", "deepseek", "zcode", "antigravity"];

#[derive(Clone)]
pub struct MobileEvents {
    path: PathBuf,
    lock: Arc<StdMutex<()>>,
    empty_stream: String,
    revision: watch::Sender<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReadRequest {
    provider: String,
    stream_id: String,
    through: u64,
    host: Option<String>,
    thread_id: Option<String>,
}

#[derive(Debug, Default)]
struct EventQuery {
    after: u64,
    wait: u64,
    stream: Option<String>,
    revision: Option<String>,
    app_updates: bool,
}

impl MobileEvents {
    pub fn new(directory: &Path) -> Arc<Self> {
        Arc::new(Self {
            path: directory.join("mobile-events.json"),
            lock: Arc::new(StdMutex::new(())),
            empty_stream: Uuid::new_v4().simple().to_string(),
            revision: watch::channel(0).0,
        })
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    pub fn notify_changed(&self) {
        self.revision.send_modify(|v| *v = v.wrapping_add(1));
    }

    fn commit(&self, state: &Value) -> Result<(), String> {
        write_json(&self.path, state).map_err(|error| error.to_string())?;
        self.notify_changed();
        Ok(())
    }

    pub fn checkpoint(&self) -> Result<Value, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "通知状态锁已损坏".to_owned())?;
        let state = load_state(&self.path, &self.empty_stream)?;
        Ok(json!({
            "streamId": state["streamId"],
            "cursor": state["cursor"],
        }))
    }

    pub fn chat_checkpoint(&self, thread: Uuid) -> Option<Value> {
        let mut checkpoint = self.checkpoint().ok()?;
        checkpoint["host"] = json!("local");
        checkpoint["threadId"] = json!(thread);
        Some(checkpoint)
    }

    pub fn desktop_checkpoint(&self, host: &str, session: &str) -> Option<Value> {
        let mut checkpoint = self.checkpoint().ok()?;
        checkpoint["host"] = json!(host);
        checkpoint["threadId"] = json!(session);
        Some(checkpoint)
    }

    pub(crate) fn append_event(
        &self,
        host: &str,
        thread_id: &str,
        event: &crate::notifications::LiveNotification<'_>,
    ) {
        let Ok(_guard) = self.lock.lock() else {
            return;
        };
        let kind = event.tag;
        let (provider, name) = match host {
            "local" => ("codex", "Codex"),
            crate::notifications::CLAUDE_HOST if kind == "completion" => ("claude", "Claude"),
            crate::notifications::DEEPSEEK_HOST if event.source.is_some() => {
                ("deepseek", "DeepSeek Harness")
            }
            _ => return,
        };
        let identity = format!("rust-{provider}:{thread_id}:{}:{}", event.method, event.id);
        let id = hex::encode(Sha256::digest(identity.as_bytes()));
        let Ok(mut state) = load_state(&self.path, &self.empty_stream) else {
            return;
        };
        if state["events"]
            .as_array()
            .is_some_and(|events| events.iter().any(|event| event["id"] == id))
        {
            return;
        }
        let Some(cursor) = state["cursor"].as_u64().and_then(|n| n.checked_add(1)) else {
            return;
        };
        let (title, body) = if kind == "completion" {
            (
                format!("{name} 运行已完成"),
                "有 1 次运行已完成，请打开聊天查看。",
            )
        } else {
            (
                format!("{name} 需要你的确认"),
                "有 1 项请求等待处理，请打开聊天查看。",
            )
        };
        let source = event.source;
        let mut event = json!({
            "id":id,
            "sequence":cursor,
            "threadId":thread_id,
            "host":host,
            "trace":"",
            "kind":kind,
            "title":title,
            "body":body,
            "createdAt":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
        });
        if let Some(identity) = source {
            event["source"] = json!(identity);
        }
        // Body retention and unread retention are independent.
        state["pending"]
            .as_array_mut()
            .unwrap()
            .push(metadata(&event));
        let events = state["events"].as_array_mut().unwrap();
        events.push(event);
        if events.len() > LIMIT {
            events.drain(..events.len() - LIMIT);
        }
        state["cursor"] = json!(cursor);
        if self.commit(&state).is_err() {
            eprintln!("无法保存手机通知事件");
        }
    }

    async fn snapshot(&self, parsed: &EventQuery, service: &Shared) -> Result<Value, String> {
        // Subscribe before reading so an event committed during the read cannot
        // be missed. A cancelled request never holds a blocking thread asleep.
        let mut revision_rx = self.changes();
        let started = Instant::now();
        let deadline = started + Duration::from_secs(parsed.wait);
        loop {
            revision_rx.borrow_and_update();
            let feed = self.clone();
            let after = parsed.after;
            let enabled = service.codex_enabled.load(Ordering::Acquire);
            let source = service.deepseek.current();
            let generation = source.as_ref().map(|entry| entry.generation);
            let mut snapshot = tokio::task::spawn_blocking(move || {
                let _guard = feed
                    .lock
                    .lock()
                    .map_err(|_| "通知状态锁已损坏".to_owned())?;
                build_snapshot(
                    &feed.path,
                    &feed.empty_stream,
                    after,
                    enabled,
                    source.as_ref().map(|entry| entry.identity.as_str()),
                )
            })
            .await
            .map_err(|_| "手机通知读取任务失败".to_owned())??;
            if service.deepseek.current().map(|entry| entry.generation) != generation {
                continue;
            }
            for (client, available) in [
                ("claude", service.claude.available()),
                ("deepseek", generation.is_some()),
            ] {
                if !available {
                    continue;
                }
                let unread = snapshot["unread"][client].clone();
                snapshot["clients"].as_array_mut().unwrap().push(json!({
                    "id":client, "connected":false, "enabled":true, "unread":unread
                }));
            }
            let token = revision(&snapshot);
            if Instant::now() >= deadline
                || snapshot["enabled"] != true
                || snapshot["cursor"] != parsed.after
                || parsed.stream.as_deref() != snapshot["streamId"].as_str()
                || parsed.revision.as_ref() != Some(&token)
            {
                add_event_age(&mut snapshot);
                snapshot["longPoll"] = json!(60);
                snapshot["revision"] = json!(token);
                snapshot["timing"] = json!({"waitMs": started.elapsed().as_secs_f64() * 1000.0});
                return Ok(snapshot);
            }
            let _ = tokio::time::timeout_at(deadline, revision_rx.changed()).await;
        }
    }

    pub fn acknowledge(&self, request: ReadRequest) -> Result<(), String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "通知状态锁已损坏".to_owned())?;
        validate_read_request(&request)?;
        let mut state = load_state(&self.path, &self.empty_stream)?;
        if request.stream_id != state["streamId"].as_str().unwrap_or_default()
            || request.through > state["cursor"].as_u64().unwrap_or_default()
        {
            return Err("通知状态已变化，请刷新后重试".into());
        }
        let pending = state["pending"].take();
        let Value::Array(pending) = pending else {
            return Err("通知状态文件格式无效".into());
        };
        let mut seen = state["seen"].as_object().cloned().unwrap_or_default();
        let mut session_seen = state["sessionSeen"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let scoped = request.host.is_some() || request.thread_id.is_some();
        if scoped {
            let host = request.host.as_deref().unwrap_or_default();
            let thread_id = request.thread_id.as_deref().unwrap_or_default();
            let key = session_key(host, thread_id);
            let current = seen
                .get(&request.provider)
                .and_then(Value::as_u64)
                .unwrap_or_default()
                .max(
                    session_seen
                        .get(&key)
                        .and_then(Value::as_u64)
                        .unwrap_or_default(),
                );
            if request.through <= current
                || !pending.iter().any(|event| {
                    event["host"] == host
                        && event["threadId"] == thread_id
                        && event["sequence"].as_u64().unwrap_or_default() <= request.through
                })
            {
                return Ok(());
            }
            session_seen.insert(key.clone(), json!(request.through));
            state["sessionSeen"] = Value::Object(session_seen.clone());
            state["pending"] = Value::Array(
                pending
                    .into_iter()
                    .filter(|event| {
                        !(event["host"] == host
                            && event["threadId"] == thread_id
                            && event["sequence"].as_u64().unwrap_or_default() <= request.through)
                    })
                    .collect(),
            );
            return self.commit(&state);
        }

        let known = known_clients(&pending, &seen, &session_seen);
        let providers = if request.provider == "all" {
            known
        } else if known.contains(&request.provider) {
            HashSet::from([request.provider.clone()])
        } else {
            HashSet::new()
        };
        if providers.iter().all(|provider| {
            request.through
                <= seen
                    .get(provider)
                    .and_then(Value::as_u64)
                    .unwrap_or_default()
        }) {
            return Ok(());
        }
        for provider in &providers {
            let current = seen
                .get(provider)
                .and_then(Value::as_u64)
                .unwrap_or_default();
            seen.insert(provider.clone(), json!(current.max(request.through)));
        }
        session_seen.retain(|key, cursor| {
            let client = serde_json::from_str::<Vec<String>>(key)
                .ok()
                .and_then(|parts| parts.first().cloned())
                .and_then(|host| client_for_host(&host));
            cursor.as_u64().unwrap_or_default()
                > client
                    .and_then(|client| seen.get(&client).and_then(Value::as_u64))
                    .unwrap_or_default()
        });
        state["seen"] = Value::Object(seen.clone());
        state["sessionSeen"] = Value::Object(session_seen.clone());
        state["pending"] = Value::Array(
            pending
                .into_iter()
                .filter(|event| {
                    event["sequence"].as_u64().unwrap_or_default()
                        > seen
                            .get(&client_for_event(event))
                            .and_then(Value::as_u64)
                            .unwrap_or_default()
                })
                .collect(),
        );
        self.commit(&state)
    }
}

fn default_state(stream_id: &str) -> Value {
    json!({
        "streamId": stream_id,
        "cursor": 0,
        "events": [],
        "pending": [],
        "seen": {},
        "sessionSeen": {}
    })
}

fn load_state(path: &Path, empty_stream: &str) -> Result<Value, String> {
    let mut state: Value = match std::fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| "通知状态文件格式无效".to_owned())?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(default_state(empty_stream));
        }
        Err(_) => return Err("无法读取通知状态文件".to_owned()),
    };
    if !state.is_object() {
        return Err("通知状态文件格式无效".to_owned());
    }
    if state["streamId"].as_str().is_none_or(str::is_empty) {
        state["streamId"] = json!(empty_stream);
    }
    if state["cursor"].as_u64().is_none() {
        state["cursor"] = json!(0);
    }
    if !state["events"].is_array() {
        state["events"] = json!([]);
    }
    if !state["seen"].is_object() {
        state["seen"] = json!({});
    }
    if !state["sessionSeen"].is_object() {
        state["sessionSeen"] = json!({});
    }
    if !state["pending"].is_array() {
        let events = state["events"].as_array().unwrap();
        state["pending"] = Value::Array(pending_events(&state, events));
    }
    let events = state["events"].as_array_mut().unwrap();
    if events.len() > LIMIT {
        events.drain(..events.len() - LIMIT);
    }
    Ok(state)
}

fn pending_events(state: &Value, events: &[Value]) -> Vec<Value> {
    events
        .iter()
        .filter(|event| {
            event["sequence"].as_u64().unwrap_or_default() > seen_for_event(state, event)
        })
        .map(metadata)
        .collect()
}

fn metadata(event: &Value) -> Value {
    let mut row = json!({
        "sequence": event["sequence"],
        "host": event["host"],
        "threadId": event["threadId"],
        "kind": event["kind"]
    });
    if let Some(source) = event.get("source") {
        row["source"] = source.clone();
    }
    row
}

fn session_key(host: &str, thread_id: &str) -> String {
    serde_json::to_string(&[host, thread_id]).unwrap_or_default()
}

fn client_for_host(host: &str) -> Option<String> {
    desktop_client(host)
        .map(str::to_owned)
        .or_else(|| (host == "local").then(|| "codex".to_owned()))
}

fn provider_for_host(host: &str) -> String {
    desktop_provider(host).unwrap_or("codex").to_owned()
}

fn client_for_event(event: &Value) -> String {
    event["host"]
        .as_str()
        .and_then(client_for_host)
        .unwrap_or_else(|| "codex".to_owned())
}

fn seen_for_event(state: &Value, event: &Value) -> u64 {
    let client = client_for_event(event);
    let seen = state["seen"][&client].as_u64().unwrap_or_default();
    let session = state["sessionSeen"][session_key(
        event["host"].as_str().unwrap_or_default(),
        event["threadId"].as_str().unwrap_or_default(),
    )]
    .as_u64()
    .unwrap_or_default();
    seen.max(session)
}

fn known_clients(
    pending: &[Value],
    seen: &Map<String, Value>,
    session_seen: &Map<String, Value>,
) -> HashSet<String> {
    let mut known: HashSet<String> = PROVIDERS.iter().map(|value| (*value).to_owned()).collect();
    for event in pending {
        known.insert(client_for_event(event));
    }
    known.extend(seen.keys().cloned());
    for key in session_seen.keys() {
        if let Ok(parts) = serde_json::from_str::<Vec<String>>(key)
            && let Some(host) = parts.first()
            && let Some(client) = client_for_host(host)
        {
            known.insert(client);
        }
    }
    known
}

fn build_snapshot(
    path: &Path,
    empty_stream: &str,
    after: u64,
    codex_enabled: bool,
    deepseek: Option<&str>,
) -> Result<Value, String> {
    if after > MAX_AFTER {
        return Err("通知游标格式不正确".into());
    }
    let state = load_state(path, empty_stream)?;
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let enabled = settings(directory)
        .ok()
        .and_then(|value| value["mobileEnabled"].as_bool())
        .unwrap_or(false);
    let policies =
        NotificationPolicies::load(directory).map_err(|_| "通知策略暂不可用".to_owned())?;
    let allowed = |event: &&Value| {
        let visible = match client_for_event(event).as_str() {
            "codex" => codex_enabled,
            "deepseek" => deepseek.is_some_and(|id| event["source"] == id),
            _ => true,
        };
        visible && policies.allows(event)
    };
    let mut counts = BTreeMap::new();
    for provider in PROVIDERS {
        counts.insert(provider.to_owned(), 0u64);
    }
    let mut events = Vec::new();
    let mut summary = BTreeMap::new();
    if enabled {
        for event in state["pending"].as_array().unwrap().iter().filter(allowed) {
            let provider = provider_for_host(event["host"].as_str().unwrap_or_default());
            if let Some(count) = counts.get_mut(&provider) {
                *count += 1;
            }
        }
        for item in state["events"].as_array().unwrap().iter().filter(allowed) {
            let provider = provider_for_host(item["host"].as_str().unwrap_or_default());
            let client_id = client_for_event(item);
            let sequence = item["sequence"].as_u64().unwrap_or_default();
            let mut event = item.clone();
            if let Some(row) = event.as_object_mut() {
                row.remove("source");
            }
            event["provider"] = json!(provider.clone());
            event["clientId"] = json!(client_id);
            event["unread"] = json!(sequence > seen_for_event(&state, &event));
            summary.insert(
                provider.clone(),
                json!({"provider":provider,"kind":event["kind"],"sequence":sequence}),
            );
            if sequence > after {
                events.push(event);
            }
        }
    }
    let clients = vec![json!({
        "id":"codex",
        "connected":false,
        "enabled":codex_enabled,
        "unread":counts.get("codex").copied().unwrap_or_default()
    })];
    Ok(json!({
        "streamId":state["streamId"],
        "cursor":state["cursor"],
        "unread":counts,
        "seen":state["seen"],
        "summary":summary.into_values().collect::<Vec<_>>(),
        "events":events,
        "enabled":enabled,
        "clients":clients
    }))
}

fn revision(snapshot: &Value) -> String {
    let mut state = snapshot.clone();
    if let Some(object) = state.as_object_mut() {
        object.remove("events");
    }
    hex::encode(&Sha256::digest(serde_json::to_vec(&state).unwrap_or_default())[..16])
}

fn add_event_age(snapshot: &mut Value) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    if let Some(events) = snapshot["events"].as_array_mut() {
        for event in events {
            if let Some(created) = event["createdAt"].as_f64() {
                event["ageMs"] = json!(((now - created).max(0.0) * 1000.0).round());
            }
        }
    }
}

fn validate_read_request(request: &ReadRequest) -> Result<(), String> {
    let valid_provider = PROVIDERS.contains(&request.provider.as_str())
        || desktop_client(&format!("desktop:{}", request.provider)).is_some()
        || request.provider == "all";
    if !valid_provider {
        return Err("通知已读参数无效".into());
    }
    if request.host.is_some() != request.thread_id.is_some() {
        return Err("通知已读会话无效".into());
    }
    if let (Some(host), Some(thread_id)) = (&request.host, &request.thread_id)
        && (!(1..=256).contains(&host.len())
            || !(1..=512).contains(&thread_id.len())
            || host.chars().any(char::is_control)
            || thread_id.chars().any(char::is_control)
            || client_for_host(host).as_deref() != Some(request.provider.as_str()))
    {
        return Err("通知已读会话无效".into());
    }
    Ok(())
}

fn parse_query(raw: &str) -> Result<EventQuery, String> {
    let mut values: HashMap<String, String> = HashMap::new();
    for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
        values.entry(key.into_owned()).or_insert(value.into_owned());
    }
    let after = values.get("after").map(String::as_str).unwrap_or("0");
    let wait = values.get("wait").map(String::as_str).unwrap_or("0");
    if !after.is_ascii() || !after.bytes().all(|byte| byte.is_ascii_digit()) || after.len() > 16 {
        return Err("通知游标格式不正确".into());
    }
    if !wait.is_ascii() || !wait.bytes().all(|byte| byte.is_ascii_digit()) || wait.len() > 2 {
        return Err("通知等待参数无效".into());
    }
    let wait = wait
        .parse::<u64>()
        .map_err(|_| "通知等待参数无效".to_owned())?;
    if wait > 60 {
        return Err("通知等待参数无效".into());
    }
    let stream = values.get("streamId").cloned();
    if stream.as_deref().is_some_and(|value| {
        value.is_empty() || value.len() > 128 || value.chars().any(char::is_control)
    }) {
        return Err("通知等待参数无效".into());
    }
    let revision = values.get("revision").cloned();
    if revision.as_deref().is_some_and(|value| {
        value.len() != 32
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    }) {
        return Err("通知等待参数无效".into());
    }
    Ok(EventQuery {
        after: after.parse().map_err(|_| "通知游标格式不正确".to_owned())?,
        wait,
        stream,
        revision,
        app_updates: values.get("appUpdates").is_some_and(|value| value == "1"),
    })
}

pub async fn events(
    State(service): State<Shared>,
    headers: HeaderMap,
    Extension(client): Extension<RequestClient>,
    RawQuery(query): RawQuery,
) -> Response {
    let query = query.unwrap_or_default();
    let parsed = match parse_query(&query) {
        Ok(parsed) => parsed,
        Err(message) => return super::api::error(StatusCode::BAD_REQUEST, &message),
    };
    let read_inbox = async {
        let mut value = match service.mobile_events.snapshot(&parsed, &service).await {
            Ok(value) => value,
            Err(message) => return super::api::error(StatusCode::SERVICE_UNAVAILABLE, &message),
        };
        if parsed.app_updates {
            let device = service
                .auth
                .session(&headers)
                .and_then(|session| session.client_info);
            value["appUpdate"] = service
                .mobile_updates
                .announcement_snapshot(device.as_ref())
                .await
                .unwrap_or_else(|_| json!({"schema":1,"checkedAt":0,"releases":[]}));
        }
        Json(value).into_response()
    };
    tokio::select! {
        biased;
        _ = service.auth.access_revoked(&headers, client) => StatusCode::UNAUTHORIZED.into_response(),
        response = read_inbox => response,
    }
}

pub async fn read(State(service): State<Shared>, Json(request): Json<ReadRequest>) -> Response {
    match service.mobile_events.acknowledge(request) {
        Ok(()) => match service.mobile_events.checkpoint() {
            Ok(checkpoint) => {
                let query = EventQuery {
                    after: checkpoint["cursor"].as_u64().unwrap_or_default(),
                    ..EventQuery::default()
                };
                match service.mobile_events.snapshot(&query, &service).await {
                    Ok(value) => Json(value).into_response(),
                    Err(message) => super::api::error(StatusCode::SERVICE_UNAVAILABLE, &message),
                }
            }
            Err(message) => super::api::error(StatusCode::SERVICE_UNAVAILABLE, &message),
        },
        Err(message) => super::api::error(StatusCode::BAD_REQUEST, &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn event(sequence: u64, host: &str, thread: &str, kind: &str) -> Value {
        json!({"id":format!("event-{sequence}"),"sequence":sequence,"host":host,"threadId":thread,
            "kind":kind,"title":"Title","body":"Body","createdAt":1.0})
    }

    #[test]
    fn snapshot_preserves_provider_client_unread_and_cursor_contract() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("mobile-events.json");
        let mut state = default_state("fixture");
        state.as_object_mut().unwrap().remove("pending");
        state["cursor"] = json!(2);
        state["events"] = json!([
            event(1, "local", "thread-a", "request"),
            event(2, "desktop:claude", "thread-b", "completion")
        ]);
        write_json(&path, &state).unwrap();
        let value = build_snapshot(&path, "fixture", 0, true, None).unwrap();
        assert_eq!(value["cursor"], 2);
        assert_eq!(value["unread"]["codex"], 1);
        assert_eq!(value["unread"]["claude"], 1);
        assert_eq!(value["events"][0]["clientId"], "codex");
        assert_eq!(value["events"][1]["provider"], "claude");
    }

    #[test]
    fn global_and_scoped_acknowledgement_keep_other_clients_unread() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("mobile-events.json");
        let mut state = default_state("fixture");
        state.as_object_mut().unwrap().remove("pending");
        state["cursor"] = json!(3);
        state["events"] = json!([
            event(1, "local", "thread-a", "request"),
            event(2, "desktop:claude", "thread-b", "request"),
            event(3, "local", "thread-c", "completion")
        ]);
        write_json(&path, &state).unwrap();
        let feed = MobileEvents::new(dir.path());
        feed.acknowledge(ReadRequest {
            provider: "codex".into(),
            stream_id: state["streamId"].as_str().unwrap().into(),
            through: 1,
            host: Some("local".into()),
            thread_id: Some("thread-a".into()),
        })
        .unwrap();
        assert_eq!(
            build_snapshot(&path, "fixture", 0, true, None).unwrap()["unread"]["codex"],
            1
        );
        feed.acknowledge(ReadRequest {
            provider: "claude".into(),
            stream_id: state["streamId"].as_str().unwrap().into(),
            through: 2,
            host: None,
            thread_id: None,
        })
        .unwrap();
        let value = build_snapshot(&path, "fixture", 0, true, None).unwrap();
        assert_eq!(value["unread"]["claude"], 0);
        assert_eq!(value["unread"]["codex"], 1);
    }

    #[test]
    fn evicting_bodies_preserves_pending_counts_and_scoped_acknowledgement() {
        let dir = tempdir().unwrap();
        let feed = MobileEvents::new(dir.path());
        let mut state = default_state("fixture");
        state["cursor"] = json!(200);
        state["events"] = json!(
            (1..=200)
                .map(|i| event(i, "local", if i == 1 { "old" } else { "recent" }, "request"))
                .collect::<Vec<_>>()
        );
        state.as_object_mut().unwrap().remove("pending");
        write_json(&feed.path, &state).unwrap();
        let thread = Uuid::new_v4();
        let value = json!({"method":"turn/completed","params":{"threadId":thread, "turn":{"id":"last","status":"completed","items":[]}}});
        feed.append_event(
            "local",
            &thread.to_string(),
            &crate::notifications::live_notification(thread, &value).unwrap(),
        );
        let snapshot = build_snapshot(&feed.path, "fixture", 0, true, None).unwrap();
        assert_eq!(snapshot["events"].as_array().unwrap().len(), LIMIT);
        assert_eq!(snapshot["events"][0]["sequence"], 2);
        assert_eq!(snapshot["unread"]["codex"], 201);
        feed.acknowledge(ReadRequest {
            provider: "codex".into(),
            stream_id: "fixture".into(),
            through: 1,
            host: Some("local".into()),
            thread_id: Some("old".into()),
        })
        .unwrap();
        let snapshot = build_snapshot(&feed.path, "fixture", 201, true, None).unwrap();
        assert_eq!(snapshot["unread"]["codex"], 200);
        assert_eq!(snapshot["events"], json!([]));
    }

    #[test]
    fn query_bounds_reject_invalid_wait_and_revision() {
        assert!(parse_query("after=0&wait=61").is_err());
        assert!(parse_query("after=0&revision=ABC").is_err());
        assert!(parse_query("after=0&streamId=%00").is_err());
        assert!(parse_query("after=0&wait=2").is_ok());
    }

    #[test]
    fn codex_watch_projects_only_approval_and_completion_events() {
        let dir = tempdir().unwrap();
        let feed = MobileEvents::new(dir.path());
        let thread = Uuid::new_v4();
        let initial = feed.checkpoint().unwrap();
        let apply = |value: Value| {
            if let Some(event) = crate::notifications::live_notification(thread, &value) {
                feed.append_event("local", &thread.to_string(), &event);
            }
        };
        for _ in 0..2 {
            apply(
                json!({"method":"item/commandExecution/requestApproval","params":{"threadId":thread,
                    "turnId":"turn-1","itemId":"item-1","startedAtMs":1,"kind":"command"},"id":7}),
            );
            apply(json!({"method":"turn/completed","params":{"threadId":thread,"turnId":"flat"}}));
            apply(
                json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"turn-1","status":"completed","items":[]}}}),
            );
            apply(
                json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"turn-2","status":"completed","items":[]}}}),
            );
        }
        apply(json!({"method":"turn/started","params":{"threadId":thread,"turnId":"turn-3"}}));
        apply(json!({"method":"turn/completed","params":{"threadId":thread}}));
        apply(
            json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"no-state","items":[]}}}),
        );
        apply(
            json!({"method":"item/commandExecution/requestApproval","id":10,"params":{"threadId":thread}}),
        );
        for status in ["failed", "interrupted", "inProgress", "success"] {
            apply(
                json!({"method":"turn/completed","params":{"threadId":thread,
                "turn":{"id":status,"status":status,"items":[]}}}),
            );
        }
        apply(
            json!({"method":"turn/completed","params":{"threadId":thread,"turnId":"a","turn":{"id":"b"}}}),
        );
        apply(
            json!({"method":"item/permissions/requestApproval","id":8,"params":{"threadId":Uuid::new_v4()}}),
        );
        apply(
            json!({"method":"item/permissions/requestApproval","id":null,"params":{"threadId":thread}}),
        );
        assert_eq!(initial["streamId"], feed.checkpoint().unwrap()["streamId"]);
        let value = build_snapshot(&feed.path, &feed.empty_stream, 0, true, None).unwrap();
        assert_eq!(value["cursor"], 3);
        assert_eq!(value["events"].as_array().unwrap().len(), 3);
    }
}
