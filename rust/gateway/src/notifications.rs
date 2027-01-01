use crate::accounts::outlook;
use crate::api::{Shared, error};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_providers::deepseek::{Notice, NotificationScanner};
use bridge_providers::notifications::{
    MAX_RESPONSE_BYTES, NotificationEventKind, WebhookContext, build_bark_request,
    build_ntfy_request, build_pushplus_request, build_test_request, build_webhook_request,
    channels, delivery_key, format_task_notification, read_json, retry_backoff_seconds,
    save_settings, save_webhook_endpoint, settings, validate_delivery_response, visible_webhook,
    webhook_config, write_json, write_notification_status,
};
use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use std::path::Path as FsPath;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;
pub(crate) mod system;

const POLICY_DEFAULTS: [(&str, bool); 2] = [("requests", true), ("completion", true)];
pub(crate) const CLAUDE_HOST: &str = "desktop:claude";
pub(crate) const DEEPSEEK_HOST: &str = "desktop:deepseek";

fn data_dir(service: &Shared) -> &FsPath {
    service.profile_root.as_path()
}

fn policy_path(service: &Shared) -> std::path::PathBuf {
    data_dir(service).join("notification-policies.json")
}

fn default_policies() -> Value {
    json!({"requests":true,"completion":true,"chats":{}})
}

fn policy_error() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "通知策略暂不可用")
}

fn policies(directory: &FsPath) -> Result<Value, Response> {
    let value = read_json(
        &directory.join("notification-policies.json"),
        default_policies(),
    )
    .map_err(|_| policy_error())?;
    let object = value.as_object().ok_or_else(policy_error)?;
    if !POLICY_DEFAULTS
        .iter()
        .all(|(key, _)| object.get(*key).is_some_and(Value::is_boolean))
        || !object.get("chats").is_none_or(Value::is_object)
    {
        return Err(policy_error());
    }
    Ok(value)
}

pub(crate) struct NotificationPolicies {
    defaults: Value,
    watches: Value,
}

struct ChatPolicy<'a> {
    requests: &'a str,
    completion: &'a str,
    request_enabled: bool,
    completion_enabled: bool,
}

impl NotificationPolicies {
    pub(crate) fn load(directory: &FsPath) -> Result<Self, Response> {
        let defaults = policies(directory)?;
        let watches = read_json(&directory.join("notification-watches.json"), json!([]))
            .map_err(|_| policy_error())?;
        if !watches.is_array() {
            return Err(policy_error());
        }
        Ok(Self { defaults, watches })
    }

    fn resolve(&self, thread: &str, host: &str) -> Result<ChatPolicy<'_>, Response> {
        let key = format!("{host}|{thread}");
        let legacy = self
            .watches
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["host"] == host && row["id"] == thread);
        let choices = &self.defaults["chats"][key];
        let resolve = |field: &str, fallback| {
            let choice = match choices.get(field) {
                Some(value) => value.as_str().ok_or_else(policy_error)?,
                None => fallback,
            };
            let enabled = match choice {
                "on" => true,
                "off" => false,
                "inherit" => self.defaults[field] == true,
                _ => return Err(policy_error()),
            };
            Ok((choice, enabled))
        };
        let (requests, request_enabled) =
            resolve("requests", if legacy.is_some() { "on" } else { "inherit" })?;
        let completion_fallback = match legacy {
            Some(row) if row["notifyOnCompletion"] == true => "on",
            Some(_) => "off",
            None => "inherit",
        };
        let (completion, completion_enabled) = resolve("completion", completion_fallback)?;
        Ok(ChatPolicy {
            requests,
            completion,
            request_enabled,
            completion_enabled,
        })
    }

    pub(crate) fn allows(&self, event: &Value) -> bool {
        let (Some(thread), Some(host)) = (event["threadId"].as_str(), event["host"].as_str())
        else {
            return false;
        };
        self.resolve(thread, host)
            .is_ok_and(|policy| match event["kind"].as_str() {
                Some("completion") => policy.completion_enabled,
                Some("request" | "attention") => policy.request_enabled,
                _ => false,
            })
    }
}

fn effective_policy(service: &Shared, thread: &str, host: &str) -> Result<Value, Response> {
    let policies = NotificationPolicies::load(data_dir(service))?;
    let policy = policies.resolve(thread, host)?;
    Ok(json!({
        "available": notification_available(service),
        "watching": policy.request_enabled || policy.completion_enabled,
        "notifyOnRequest": policy.request_enabled,
        "notifyOnCompletion": policy.completion_enabled,
        "requests": policy.requests,
        "completion": policy.completion
    }))
}

fn notification_available(service: &Shared) -> bool {
    let config = settings(data_dir(service)).unwrap_or_else(|_| json!({}));
    config
        .get("mobileEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || channels(&config).is_ok_and(|active| !active.is_empty())
}

fn bad_notification(message: impl Into<String>) -> Response {
    error(StatusCode::BAD_REQUEST, &message.into())
}

fn notification_failure(
    error_value: bridge_providers::notifications::NotificationError,
) -> Response {
    match error_value {
        bridge_providers::notifications::NotificationError::Io(message) => {
            error(StatusCode::SERVICE_UNAVAILABLE, &message)
        }
        other => bad_notification(other.to_string()),
    }
}

fn object_with_only<'a>(
    value: &'a Value,
    allowed: &[&str],
    message: &str,
) -> Result<&'a Map<String, Value>, Response> {
    let Some(object) = value.as_object() else {
        return Err(bad_notification(message));
    };
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(bad_notification(message));
    }
    Ok(object)
}

fn visible_channel(config: &Value, channel: &str) -> Result<Value, Response> {
    match channel {
        "ntfy" => Ok(json!({
            "enabled":config.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            "server":config.get("server").and_then(Value::as_str).unwrap_or_default(),
            "topic":config.get("topic").and_then(Value::as_str).unwrap_or_default(),
            "hasToken":config.get("token").and_then(Value::as_str).is_some_and(|value| !value.is_empty())
        })),
        "bark" => Ok(json!({
            "barkEnabled":config.get("barkEnabled").and_then(Value::as_bool).unwrap_or(false),
            "barkServer":config.get("barkServer").and_then(Value::as_str).unwrap_or_default(),
            "hasBarkKey":config.get("barkKey").and_then(Value::as_str).is_some_and(|value| !value.is_empty())
        })),
        "pushplus" => Ok(json!({
            "pushplusEnabled":config.get("pushplusEnabled").and_then(Value::as_bool).unwrap_or(false),
            "hasPushplusToken":config.get("pushplusToken").and_then(Value::as_str).is_some_and(|value| !value.is_empty())
        })),
        "webhook" => Ok(visible_webhook(config)),
        _ => Err(error(StatusCode::NOT_FOUND, "未知通知通道")),
    }
}

pub(crate) async fn defaults(State(service): State<Shared>, body: Option<Json<Value>>) -> Response {
    if let Some(Json(value)) = body {
        let object =
            match object_with_only(&value, &["requests", "completion"], "通知开关格式不正确")
            {
                Ok(object) => object,
                Err(response) => return response,
            };
        if object.len() != 2 || !object.values().all(Value::is_boolean) {
            return bad_notification("通知开关格式不正确");
        }
        let _guard = service.profile_write_lock.lock().await;
        let mut current = match policies(data_dir(&service)) {
            Ok(value) => value,
            Err(response) => return response,
        };
        current["requests"] = object.get("requests").cloned().unwrap_or(Value::Bool(true));
        current["completion"] = object
            .get("completion")
            .cloned()
            .unwrap_or(Value::Bool(true));
        if let Err(error_value) = write_json(&policy_path(&service), &current) {
            return notification_failure(error_value);
        }
        service.mobile_events.notify_changed();
    }
    match policies(data_dir(&service)) {
        Ok(value) => Json(json!({"requests":value["requests"],"completion":value["completion"]}))
            .into_response(),
        Err(response) => response,
    }
}

pub(crate) async fn common(State(service): State<Shared>, body: Option<Json<Value>>) -> Response {
    const FIELDS: [&str; 6] = [
        "includeTitle",
        "includeAnswer",
        "clickBase",
        "securityEnabled",
        "addressEnabled",
        "addressName",
    ];
    if let Some(Json(value)) = body {
        if let Err(response) = object_with_only(&value, &FIELDS, "通知配置格式不正确") {
            return response;
        }
        let _guard = service.profile_write_lock.lock().await;
        let saved = match save_settings(data_dir(&service), &value) {
            Ok(value) => value,
            Err(error_value) => return notification_failure(error_value),
        };
        return Json(select_fields(&saved, &FIELDS)).into_response();
    }
    match settings(data_dir(&service)) {
        Ok(config) => Json(select_fields(&config, &FIELDS)).into_response(),
        Err(error_value) => notification_failure(error_value),
    }
}

fn select_fields(config: &Value, fields: &[&str]) -> Value {
    let mut output = Map::new();
    for field in fields {
        if let Some(value) = config.get(*field) {
            output.insert((*field).to_owned(), value.clone());
        }
    }
    Value::Object(output)
}

pub(crate) async fn channel(
    State(service): State<Shared>,
    Path(channel): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    if !matches!(channel.as_str(), "ntfy" | "bark" | "pushplus" | "webhook") {
        return error(StatusCode::NOT_FOUND, "未知通知通道");
    }
    if let Some(Json(value)) = body {
        let allowed: &[&str] = match channel.as_str() {
            "ntfy" => &["enabled", "server", "topic", "token", "clearToken"],
            "bark" => &["barkEnabled", "barkServer", "barkKey", "clearBarkKey"],
            "pushplus" => &["pushplusEnabled", "pushplusToken", "clearPushplusToken"],
            "webhook" => &[
                "webhookEnabled",
                "webhookUrl",
                "webhookHeaders",
                "webhookBodyTemplate",
                "webhookProvider",
                "webhookSignEnabled",
                "webhookSignSecret",
                "clearWebhookUrl",
                "clearWebhookHeaders",
                "clearWebhookSignSecret",
            ],
            _ => unreachable!(),
        };
        if let Err(response) = object_with_only(&value, allowed, "通知配置格式不正确") {
            return response;
        }
        let _guard = service.profile_write_lock.lock().await;
        let saved = match save_settings(data_dir(&service), &value) {
            Ok(value) => value,
            Err(error_value) => return notification_failure(error_value),
        };
        return match visible_channel(&saved, &channel) {
            Ok(value) => Json(value).into_response(),
            Err(response) => response,
        };
    }
    match settings(data_dir(&service)).map_err(notification_failure) {
        Ok(config) => match visible_channel(&config, &channel) {
            Ok(value) => Json(value).into_response(),
            Err(response) => response,
        },
        Err(response) => response,
    }
}

pub(crate) async fn webhook_endpoint(
    State(service): State<Shared>,
    Json(value): Json<Value>,
) -> Response {
    let _guard = service.profile_write_lock.lock().await;
    match save_webhook_endpoint(data_dir(&service), &value) {
        Ok((config, selected)) => {
            let mut output = visible_webhook(&config)
                .as_object()
                .cloned()
                .unwrap_or_default();
            output.insert("selectedWebhookId".into(), json!(selected));
            Json(Value::Object(output)).into_response()
        }
        Err(error_value) => notification_failure(error_value),
    }
}

pub(crate) async fn webhook_url(
    State(service): State<Shared>,
    Json(value): Json<Value>,
) -> Response {
    let object = match object_with_only(&value, &["webhookId"], "Webhook 地址读取请求格式不正确")
    {
        Ok(object) => object,
        Err(response) => return response,
    };
    let id = object
        .get("webhookId")
        .and_then(Value::as_str)
        .unwrap_or("legacy");
    match settings(data_dir(&service)).and_then(|config| {
        webhook_config(&config, id).map(|row| {
            row.get("webhookUrl")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
    }) {
        Ok(url) => Json(json!({"webhookUrl":url})).into_response(),
        Err(error_value) => notification_failure(error_value),
    }
}

async fn bounded_response(response: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut stream = response.bytes_stream();
    let mut output = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "通知测试失败，请检查服务地址、认证和网络".to_owned())?;
        if output.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("通知服务响应过大，测试已停止".into());
        }
        output.extend_from_slice(&chunk);
    }
    Ok(output)
}

pub(crate) async fn channel_test(
    State(service): State<Shared>,
    Path(channel): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    let value = body.map(|Json(value)| value).unwrap_or_else(|| json!({}));
    let config = match settings(data_dir(&service)) {
        Ok(config) => config,
        Err(error_value) => return notification_failure(error_value),
    };
    if !matches!(channel.as_str(), "ntfy" | "bark" | "pushplus" | "webhook") {
        return error(StatusCode::NOT_FOUND, "未知通知通道");
    }
    if let Err(response) = object_with_only(&value, &["webhookId"], "通知测试请求无效") {
        return response;
    }
    let request = match build_test_request(&config, &channel, value.get("webhookId")) {
        Ok(request) => request,
        Err(error_value) => return notification_failure(error_value),
    };
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10));
    if request.bypass_system_proxy {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(client) => client,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "通知客户端初始化失败"),
    };
    let mut outbound = client.post(&request.url).body(request.body);
    for (name, value) in request.headers {
        outbound = outbound.header(name, value);
    }
    let response = match outbound.send().await {
        Ok(response) => response,
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "通知测试失败，请检查服务地址、认证和网络",
            );
        }
    };
    let status = response.status().as_u16();
    let bytes = match bounded_response(response).await {
        Ok(bytes) => bytes,
        Err(message) => return error(StatusCode::SERVICE_UNAVAILABLE, &message),
    };
    if validate_delivery_response(&request.provider, status, &bytes).is_err() {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "通知测试未被服务接受，请检查服务地址、认证和网络",
        );
    }
    Json(json!({"ok":true,"message":"测试通知已被服务接受"})).into_response()
}

pub(crate) async fn session(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(query): Query<SessionNotificationQuery>,
    method: Method,
    body: Option<Json<Value>>,
) -> Response {
    if query.host.as_deref().is_some_and(|host| host != "local") {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if method == Method::POST && service.library.history(id, 1).await.is_err() {
        return error(StatusCode::NOT_FOUND, "会话不存在或尚未可读");
    }
    chat_policy(service, "local", &id.to_string(), method, body).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DesktopNotificationQuery {
    session_id: String,
    entry: Option<String>,
}

async fn claude_session_exists(service: &Shared, id: &str) -> bool {
    if service.claude.session_uuid(id).is_none() {
        return false;
    }
    let store = service.claude.clone();
    let session = id.to_owned();
    matches!(
        tokio::time::timeout(
            Duration::from_secs(5),
            tokio::task::spawn_blocking(move || { store.verify_notification_session(&session) })
        )
        .await,
        Ok(Ok(Ok(())))
    )
}

pub(crate) async fn claude_session(
    State(service): State<Shared>,
    Query(query): Query<DesktopNotificationQuery>,
    method: Method,
    body: Option<Json<Value>>,
) -> Response {
    if query.entry.is_some_and(|entry| !entry.is_empty()) {
        return bad_notification("当前只支持已选择的 Claude CLI 配置");
    }
    if !claude_session_exists(&service, &query.session_id).await {
        return error(StatusCode::NOT_FOUND, "会话不存在或尚未可读");
    }
    chat_policy(service, CLAUDE_HOST, &query.session_id, method, body).await
}

pub(crate) async fn deepseek_session(
    State(service): State<Shared>,
    Query(query): Query<DesktopNotificationQuery>,
    method: Method,
    body: Option<Json<Value>>,
) -> Response {
    if query.entry.is_some_and(|entry| !entry.is_empty()) {
        return bad_notification("只支持当前绑定的 Harness 档案");
    }
    let Some(entry) = service.deepseek.current() else {
        return crate::api::deepseek::disabled();
    };
    if !service
        .deepseek
        .notification_session(entry.generation, &query.session_id, None)
        .await
    {
        return error(StatusCode::NOT_FOUND, "会话不存在或尚未可读");
    }
    // Coordinate local policy writes with profile removal. Reads never
    // reserve a native action or require a live agent.
    let _guard = if method == Method::POST {
        Some(service.deepseek_controls.dispatch.lock().await)
    } else {
        None
    };
    if !service.deepseek.active(entry.generation) {
        return crate::api::deepseek::disabled();
    }
    chat_policy(
        service.clone(),
        DEEPSEEK_HOST,
        &query.session_id,
        method,
        body,
    )
    .await
}

async fn chat_policy(
    service: Shared,
    host: &str,
    id: &str,
    method: Method,
    body: Option<Json<Value>>,
) -> Response {
    if body.is_some() != (method == Method::POST) {
        return bad_notification("聊天通知设置格式不正确");
    }
    if let Some(Json(value)) = body {
        let object = match object_with_only(
            &value,
            &["requests", "completion"],
            "聊天通知设置格式不正确",
        ) {
            Ok(object) => object,
            Err(response) => return response,
        };
        if object.len() != 2
            || !object.values().all(|value| {
                value
                    .as_str()
                    .is_some_and(|choice| ["inherit", "on", "off"].contains(&choice))
            })
        {
            return bad_notification("聊天通知设置格式不正确");
        }
        let _guard = service.profile_write_lock.lock().await;
        let mut current = match policies(data_dir(&service)) {
            Ok(value) => value,
            Err(response) => return response,
        };
        if !current["chats"].is_object() {
            current["chats"] = json!({});
        }
        let chats = current["chats"].as_object_mut().unwrap();
        chats.insert(
            format!("{host}|{id}"),
            json!({"requests":object["requests"].clone(),"completion":object["completion"].clone()}),
        );
        if let Err(error_value) = write_json(&policy_path(&service), &current) {
            return notification_failure(error_value);
        }
        service.mobile_events.notify_changed();
    }
    match effective_policy(&service, id, host) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SessionNotificationQuery {
    pub(crate) host: Option<String>,
}

pub(crate) fn unix_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub(crate) struct LiveNotification<'a> {
    pub method: &'a str,
    pub tag: &'static str,
    pub id: &'a Value,
    pub source: Option<&'a str>,
}

pub(crate) fn live_notification(thread: Uuid, value: &Value) -> Option<LiveNotification<'_>> {
    let method = value.get("method")?.as_str()?;
    let id = bridge_codex::live::notification_id(thread, value)?;
    let tag = if method == "turn/completed" {
        "completion"
    } else {
        "request"
    };
    Some(LiveNotification {
        method,
        tag,
        id,
        source: None,
    })
}

pub(crate) fn on_codex_event(service: Shared, thread: Uuid, value: &Value) {
    let Some(event) = live_notification(thread, value) else {
        return;
    };
    publish_event(service, "local", thread.to_string(), event);
}

pub(crate) async fn on_claude_requests(service: &Shared, native: Uuid, generation: Uuid) {
    if !notification_available(service) || service.shutdown.is_cancelled() {
        return;
    }
    let Some(pending) =
        crate::api::claude_control::notices::pending(service, native, generation).await
    else {
        return;
    };
    for id in pending.ids {
        publish_event(
            service.clone(),
            CLAUDE_HOST,
            pending.session.clone(),
            LiveNotification {
                method: "approval/request",
                tag: "request",
                id: &json!(id),
                source: Some(&pending.source),
            },
        );
    }
}

fn source_enabled(service: &Shared, host: &str) -> bool {
    match host {
        "local" => service
            .codex_enabled
            .load(std::sync::atomic::Ordering::Acquire),
        CLAUDE_HOST => service.claude.available(),
        DEEPSEEK_HOST => service.deepseek.current().is_some(),
        _ => false,
    }
}

fn publish_event(
    service: Shared,
    host: &'static str,
    thread_text: String,
    event: LiveNotification<'_>,
) {
    if service.shutdown.is_cancelled() || !source_enabled(&service, host) {
        return;
    }
    let tag = event.tag;
    let source = event.source.map(str::to_owned);
    let Ok(policy) = effective_policy(&service, &thread_text, host) else {
        return;
    };
    let field = if tag == "completion" {
        "notifyOnCompletion"
    } else {
        "notifyOnRequest"
    };
    if policy[field] != true {
        return;
    }
    let Ok(config) = settings(data_dir(&service)) else {
        return;
    };
    if config["mobileEnabled"] == true {
        service
            .mobile_events
            .append_event(host, &thread_text, &event);
    }
    let Ok(targets) = channels(&config) else {
        return;
    };
    if targets.is_empty() {
        return;
    }
    let event_id = event
        .id
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| event.id.to_string());
    tokio::spawn(async move {
        enqueue(
            &service,
            host,
            &thread_text,
            &event_id,
            tag,
            source.as_deref(),
            targets,
        )
        .await;
    });
}

pub(crate) async fn queue_reset(service: &Shared, event: outlook::Notice) {
    if service.shutdown.is_cancelled() {
        return;
    }
    let Ok(targets) = settings(data_dir(service)).and_then(|config| channels(&config)) else {
        return;
    };
    if !targets.is_empty() {
        enqueue(
            service,
            outlook::HOST,
            "global",
            &event.id,
            event.kind,
            None,
            targets,
        )
        .await;
    }
}

async fn enqueue(
    service: &Shared,
    host: &str,
    thread_text: &str,
    event_id: &str,
    tag: &str,
    source: Option<&str>,
    targets: std::collections::BTreeMap<String, String>,
) {
    let _guard = service.notification_lock.lock().await;
    let path = data_dir(service).join("notification-delivery.json");
    let Ok(mut ledger) = read_json(&path, json!({})) else {
        return;
    };
    let Some(records) = ledger.as_object_mut() else {
        return;
    };
    let mut queued = false;
    for (channel, target) in targets {
        let key = delivery_key(host, thread_text, event_id, Some(tag), &target);
        if records
            .get(&key)
            .is_some_and(|old| host != outlook::HOST || old["cancelled"] != true)
        {
            continue;
        }
        let mut record = json!({
            "delivered":false,
            "attempts":0,
            "next":0,
            "time":unix_seconds(),
            "host":host,
            "thread":thread_text,
            "event":event_id,
            "kind":tag,
            "channel":channel,
            "target":target,
            "title":if host == outlook::HOST { "" } else { "聊天" }
        });
        if let Some(identity) = source {
            record["source"] = json!(identity);
        }
        records.insert(key, record);
        queued = true;
    }
    if queued && records.len() > 5000 && system::prune_history(service, records).is_err() {
        return;
    }
    if queued && write_json(&path, &ledger).is_ok() {
        service.notification_wakeup.notify_one();
    }
}

pub(crate) async fn poll_deepseek(service: &Shared, scanner: &mut NotificationScanner) {
    let Some(entry) = service
        .deepseek
        .current()
        .filter(|_| notification_available(service))
    else {
        *scanner = NotificationScanner::default();
        return;
    };
    let events = service
        .deepseek
        .poll_notifications(entry.generation, scanner)
        .await;
    for (session, event) in events {
        if !service.deepseek.active(entry.generation) {
            return;
        }
        let (method, tag, id) = match event {
            Notice::Request(id) => ("approval/request", "request", id),
            Notice::Completion(id) => ("turn/end", "completion", id),
        };
        publish_event(
            service.clone(),
            DEEPSEEK_HOST,
            session,
            LiveNotification {
                method,
                tag,
                id: &json!(id),
                source: Some(&entry.identity),
            },
        );
    }
}

pub(crate) async fn deepseek_worker(service: Shared) {
    let mut scanner = NotificationScanner::default();
    service
        .shutdown
        .run_until_cancelled(async {
            loop {
                poll_deepseek(&service, &mut scanner).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await;
}

pub(crate) async fn completion_worker(service: Shared) {
    let mut scanner = bridge_codex::CompletionScanner::default();
    let mut claude = bridge_providers::ClaudeCompletionScanner::default();
    let shutdown = service.shutdown.clone();
    shutdown
        .run_until_cancelled(async {
            loop {
                let available = notification_available(&service);
                if !available || !source_enabled(&service, "local") {
                    scanner = bridge_codex::CompletionScanner::default();
                } else if let Ok(completed) = scanner.poll(&service.codex).await {
                    for (thread, turn_id) in completed {
                        let id = Value::String(turn_id);
                        let completion = LiveNotification {
                            method: "turn/completed",
                            tag: "completion",
                            id: &id,
                            source: None,
                        };
                        publish_event(service.clone(), "local", thread.to_string(), completion);
                    }
                }
                if available && source_enabled(&service, CLAUDE_HOST) {
                    let store = service.claude.clone();
                    let mut current = std::mem::take(&mut claude);
                    let scanned = tokio::task::spawn_blocking(move || {
                        let events = current.poll(&store)?;
                        anyhow::Ok((current, events))
                    })
                    .await;
                    if let Ok(Ok((next, events))) = scanned {
                        claude = next;
                        for (session, id) in events {
                            let event = LiveNotification {
                                method: "end_turn",
                                tag: "completion",
                                id: &json!(id),
                                source: None,
                            };
                            publish_event(service.clone(), CLAUDE_HOST, session, event);
                        }
                    }
                } else {
                    claude = bridge_providers::ClaudeCompletionScanner::default();
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await;
}

pub(crate) async fn delivery_worker(service: Shared) {
    loop {
        tokio::select! {
            _ = service.shutdown.cancelled() => break,
            _ = service.notification_wakeup.notified() => {},
            _ = tokio::time::sleep(Duration::from_secs(3)) => {},
        }
        while !service.shutdown.is_cancelled() && deliver_one(&service).await {}
    }
}

pub(crate) async fn deliver_one(service: &Shared) -> bool {
    let path = data_dir(service).join("notification-delivery.json");
    let now = unix_seconds();
    let record = {
        let _guard = service.notification_lock.lock().await;
        let Ok(mut ledger) = read_json(&path, json!({})) else {
            return false;
        };
        let Some(records) = ledger.as_object_mut() else {
            return false;
        };
        let Some((key, record)) = records.iter_mut().find(|(_, value)| {
            value.get("delivered") != Some(&Value::Bool(true))
                && value
                    .get("next")
                    .and_then(Value::as_f64)
                    .unwrap_or_default()
                    <= now
                && value
                    .get("sendingUntil")
                    .and_then(Value::as_f64)
                    .unwrap_or_default()
                    <= now
        }) else {
            return false;
        };
        record["sendingUntil"] = json!(now + 30.0);
        let selected = (key.clone(), record.clone());
        if write_json(&path, &ledger).is_err() {
            return false;
        }
        selected
    };
    let (key, record) = record;
    let host = record["host"].as_str().unwrap_or_default();
    let thread = record["thread"].as_str().unwrap_or_default();
    let valid = match host {
        outlook::HOST => thread == "global",
        system::ADDRESS_HOST | system::SECURITY_HOST => thread == "global",
        "local" => Uuid::parse_str(thread).is_ok_and(|id| !id.is_nil() && id.to_string() == thread),
        CLAUDE_HOST => match record["kind"].as_str() {
            Some("completion") => claude_session_exists(service, thread).await,
            Some("request") => {
                crate::api::claude_control::notices::active(
                    service,
                    thread,
                    record["source"].as_str().unwrap_or_default(),
                    record["event"].as_str().unwrap_or_default(),
                )
                .await
            }
            _ => false,
        },
        DEEPSEEK_HOST => {
            let Some(entry) = service
                .deepseek
                .current()
                .filter(|entry| record["source"] == entry.identity)
            else {
                return cancel_delivery(service, &key).await;
            };
            let Some(id) = record["event"]
                .as_str()
                .and_then(|value| Uuid::parse_str(value).ok())
            else {
                return cancel_delivery(service, &key).await;
            };
            let request = (record["kind"] == "request").then_some(id);
            service
                .deepseek
                .notification_session(entry.generation, thread, request)
                .await
        }
        _ => false,
    };
    if !valid || (host != outlook::HOST && !system::is_host(host) && !source_enabled(service, host))
    {
        return cancel_delivery(service, &key).await;
    }
    let event_id = record["event"].as_str().unwrap_or_default();
    let channel = record["channel"].as_str().unwrap_or_default();
    let target = record["target"].as_str().unwrap_or_default();
    let config = match settings(data_dir(service)) {
        Ok(config) => config,
        Err(_) => return finish_delivery(service, &key, false, "通知配置暂不可用").await,
    };
    let active = channels(&config)
        .ok()
        .and_then(|targets| targets.get(channel).cloned());
    if active.as_deref() != Some(target) {
        return cancel_delivery(service, &key).await;
    }
    let title = record["title"].as_str().unwrap_or("聊天");
    let (heading, body, client_name, event, webhook_id, click, webhook_host, count) =
        if system::is_host(host) {
            let notice = match system::prepare(service, &record, &config).await {
                Ok(Some(notice)) => notice,
                Ok(None) => return cancel_delivery(service, &key).await,
                Err(message) => return finish_delivery(service, &key, false, &message).await,
            };
            (
                notice.title,
                notice.body,
                "",
                notice.event.to_owned(),
                delivery_key(host, thread, event_id, record["kind"].as_str(), ""),
                notice.click,
                notice.host,
                notice.count,
            )
        } else if host == outlook::HOST {
            // The ledger supplies no post text or URLs. Recheck the current feed and consent.
            let notice = outlook::pending(service, None)
                .await
                .into_iter()
                .find(|item| record["kind"] == item.kind && item.id == event_id);
            let Some(notice) = notice else {
                return cancel_delivery(service, &key).await;
            };
            (
                notice.title.to_owned(),
                notice.body,
                "",
                format!("account.{}", notice.kind),
                delivery_key(host, thread, event_id, Some(notice.kind), ""),
                config["clickBase"].as_str().unwrap_or_default().to_owned(),
                host.to_owned(),
                1,
            )
        } else {
            let kind = match record["kind"].as_str() {
                Some("completion") => NotificationEventKind::Completion,
                Some("request") => NotificationEventKind::Request,
                _ => return finish_delivery(service, &key, false, "通知类型无效").await,
            };
            let policy = match effective_policy(service, thread, host) {
                Ok(value) => value,
                Err(_) => return finish_delivery(service, &key, false, "通知策略暂不可用").await,
            };
            let policy_field = if kind == NotificationEventKind::Completion {
                "notifyOnCompletion"
            } else {
                "notifyOnRequest"
            };
            if !policy[policy_field].as_bool().unwrap_or(false) {
                return cancel_delivery(service, &key).await;
            }
            let (heading, body, client_name) =
                format_task_notification(&config, host, title, channel, kind, 1, None);
            (
                heading,
                body,
                client_name,
                kind.webhook_event().to_owned(),
                event_id.to_owned(),
                String::new(),
                host.to_owned(),
                1,
            )
        };
    let request = match channel {
        "ntfy" => build_ntfy_request(&config, &heading, &body, &click),
        "bark" => build_bark_request(&config, &heading, &body, &click),
        "pushplus" => build_pushplus_request(&config, &heading, &body, &click),
        name if name == "webhook" || name.starts_with("webhook:") => {
            let Ok(endpoint) =
                bridge_providers::notifications::webhook_channel_config(&config, name)
            else {
                return finish_delivery(service, &key, false, "Webhook 不存在").await;
            };
            build_webhook_request(
                endpoint,
                &WebhookContext {
                    title: &heading,
                    body: &body,
                    event: &event,
                    event_id: &webhook_id,
                    session_name: title,
                    client: client_name,
                    host: &webhook_host,
                    count,
                    now_millis: (now * 1000.0) as i64,
                    click: &click,
                },
            )
        }
        _ => return finish_delivery(service, &key, false, "通知通道无效").await,
    };
    let Ok(request) = request else {
        return finish_delivery(service, &key, false, "通知配置无效，请检查已保存的通道设置").await;
    };
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10));
    if request.bypass_system_proxy {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(client) => client,
        Err(_) => return finish_delivery(service, &key, false, "通知客户端初始化失败").await,
    };
    let mut outbound = client.post(&request.url).body(request.body);
    for (name, value) in request.headers {
        outbound = outbound.header(name, value);
    }
    let delivered = match outbound.send().await {
        Ok(response) => {
            let status = response.status().as_u16();
            match bounded_response(response).await {
                Ok(bytes) => validate_delivery_response(&request.provider, status, &bytes).is_ok(),
                Err(_) => false,
            }
        }
        Err(_) => false,
    };
    finish_delivery(
        service,
        &key,
        delivered,
        if delivered {
            ""
        } else {
            "发送失败，将在提醒仍开启时重试。请检查服务地址、认证和网络。"
        },
    )
    .await
}

async fn finish_delivery(service: &Shared, key: &str, delivered: bool, message: &str) -> bool {
    let _guard = service.notification_lock.lock().await;
    let path = data_dir(service).join("notification-delivery.json");
    let Ok(mut ledger) = read_json(&path, json!({})) else {
        return false;
    };
    let Some(record) = ledger
        .as_object_mut()
        .and_then(|records| records.get_mut(key))
    else {
        return false;
    };
    record.as_object_mut().unwrap().remove("sendingUntil");
    let now = unix_seconds();
    if delivered {
        record["delivered"] = Value::Bool(true);
        record["time"] = json!(now);
    } else {
        let attempts = record["attempts"]
            .as_u64()
            .unwrap_or_default()
            .saturating_add(1);
        record["attempts"] = json!(attempts);
        record["next"] = json!(now + retry_backoff_seconds(attempts as u32) as f64);
        record["time"] = json!(now);
    }
    let channel = record["channel"].as_str().unwrap_or_default().to_owned();
    let target = record["target"].clone();
    if write_json(&path, &ledger).is_err() {
        return false;
    }
    let mut status = Map::new();
    status.insert("target".into(), target);
    status.insert("error".into(), json!(message));
    if delivered {
        status.insert("lastSent".into(), json!(now));
    }
    let _ = write_notification_status(data_dir(service), Some(&channel), &status);
    !delivered
}

async fn cancel_delivery(service: &Shared, key: &str) -> bool {
    let _guard = service.notification_lock.lock().await;
    let path = data_dir(service).join("notification-delivery.json");
    let Ok(mut ledger) = read_json(&path, json!({})) else {
        return false;
    };
    let Some(record) = ledger
        .as_object_mut()
        .and_then(|records| records.get_mut(key))
    else {
        return false;
    };
    record.as_object_mut().unwrap().remove("sendingUntil");
    record["delivered"] = Value::Bool(true);
    record["cancelled"] = Value::Bool(true);
    record["time"] = json!(unix_seconds());
    write_json(&path, &ledger).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_defaults_are_explicit_and_channel_visibility_masks_secrets() {
        let value = json!({
            "enabled": true,
            "server": "https://ntfy.example",
            "topic": "topic",
            "token": "private",
            "barkEnabled": false,
            "barkServer": "https://api.day.app",
            "barkKey": "key"
        });
        assert_eq!(
            default_policies(),
            json!({"requests":true,"completion":true,"chats":{}})
        );
        let visible = visible_channel(&value, "ntfy").unwrap();
        assert_eq!(visible["hasToken"], true);
        assert!(visible.get("token").is_none());
    }

    #[test]
    fn allowed_object_rejects_unknown_fields() {
        let value = json!({"requests":true,"extra":false});
        let result = object_with_only(&value, &["requests"], "bad");
        assert!(result.is_err());
    }
}
