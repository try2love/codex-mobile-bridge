use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    io::Write,
    net::{IpAddr, Ipv6Addr},
    path::{Path, PathBuf},
};

pub const PROVIDERS: [&str; 5] = ["codex", "claude", "deepseek", "zcode", "antigravity"];

pub const DEFAULT_NTFY_SERVER: &str = "https://ntfy.sh";
pub const DEFAULT_BARK_SERVER: &str = "https://api.day.app";
pub const PUSHPLUS_ENDPOINT: &str = "https://www.pushplus.plus/send";
pub const DEFAULT_WEBHOOK_NAME: &str = "默认 Webhook";
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;

pub const DEFAULT_WEBHOOK_TEMPLATE: &str = "{\n  \"event\": \"{{event}}\",\n  \"title\": \"{{title}}\",\n  \"body\": \"{{body}}\",\n  \"session_name\": \"{{session_name}}\",\n  \"url\": \"{{url}}\"\n}";
pub const FEISHU_WEBHOOK_TEMPLATE: &str = "{\n  \"msg_type\": \"text\",\n  \"content\": {\n    \"text\": \"{{title}}\\n{{body}}\\n{{url}}\"\n  }\n}";
pub const DINGTALK_WEBHOOK_TEMPLATE: &str = "{\n  \"msgtype\": \"text\",\n  \"text\": {\n    \"content\": \"{{title}}\\n{{body}}\\n{{url}}\"\n  }\n}";
pub const DISCORD_WEBHOOK_TEMPLATE: &str = "{\n  \"content\": \"{{title}}\\n{{body}}\\n{{url}}\",\n  \"allowed_mentions\": {\n    \"parse\": []\n  }\n}";
pub const TELEGRAM_WEBHOOK_TEMPLATE: &str =
    "{\n  \"chat_id\": \"\",\n  \"text\": \"{{title}}\\n{{body}}\\n{{url}}\"\n}";

pub const WEBHOOK_FIELDS: [&str; 9] = [
    "event",
    "event_id",
    "title",
    "body",
    "session_name",
    "url",
    "client",
    "host",
    "count",
];

const UNSAFE_WEBHOOK_HEADERS: [&str; 14] = [
    "host",
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "proxy-authorization",
    "proxy-authenticate",
    "cookie",
    "set-cookie",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "expect",
];

const WEBHOOK_CONFIG_FIELDS: [&str; 7] = [
    "webhookEnabled",
    "webhookUrl",
    "webhookHeaders",
    "webhookProvider",
    "webhookSignEnabled",
    "webhookSignSecret",
    "webhookBodyTemplate",
];

const WEBHOOK_CLEAR_FIELDS: [&str; 3] = [
    "clearWebhookUrl",
    "clearWebhookHeaders",
    "clearWebhookSignSecret",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NotificationError {
    Field { message: String, field: String },
    Validation(String),
    Delivery(String),
    Io(String),
}

impl NotificationError {
    pub fn field(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Field {
            message: message.into(),
            field: field.into(),
        }
    }

    pub fn field_name(&self) -> Option<&str> {
        match self {
            Self::Field { field, .. } => Some(field.as_str()),
            _ => None,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Field { message, .. }
            | Self::Validation(message)
            | Self::Delivery(message)
            | Self::Io(message) => message.as_str(),
        }
    }
}

impl fmt::Display for NotificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for NotificationError {}

pub type NotificationResult<T> = Result<T, NotificationError>;

/// Shared notification routing for native desktop providers (`providers.py::desktop_client`).
pub fn desktop_client(host: &str) -> Option<&str> {
    let provider = host.strip_prefix("desktop:")?;
    if PROVIDERS[1..].contains(&provider) {
        return Some(provider);
    }
    if let Some((family, instance)) = provider.split_once(':')
        && matches!(family, "claude" | "deepseek")
        && instance.len() == 32
        && instance
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Some(provider);
    }
    None
}

/// Shared notification provider family (`providers.py::desktop_provider`).
pub fn desktop_provider(host: &str) -> Option<&str> {
    let client = desktop_client(host)?;
    Some(client.split_once(':').map_or(client, |(family, _)| family))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedHttpUrl {
    pub scheme: String,
    pub netloc: String,
    pub hostname: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: String,
    pub fragment: String,
    pub has_userinfo: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsedHttpUrlError;

impl ParsedHttpUrl {
    pub fn parse(raw: &str) -> Result<Self, ParsedHttpUrlError> {
        let (scheme_raw, rest) = raw.split_once("://").ok_or(ParsedHttpUrlError)?;
        if scheme_raw.is_empty()
            || !scheme_raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return Err(ParsedHttpUrlError);
        }
        let scheme = scheme_raw.to_ascii_lowercase();

        let (before_fragment, fragment) = match rest.split_once('#') {
            Some((head, frag)) => (head, frag.to_owned()),
            None => (rest, String::new()),
        };
        let (before_query, query) = match before_fragment.split_once('?') {
            Some((head, q)) => (head, q.to_owned()),
            None => (before_fragment, String::new()),
        };
        let (netloc, path) = match before_query.find('/') {
            Some(idx) => (
                before_query[..idx].to_owned(),
                before_query[idx..].to_owned(),
            ),
            None => (before_query.to_owned(), String::new()),
        };

        let has_userinfo = netloc.contains('@');
        let host_port = match netloc.rsplit_once('@') {
            Some((_, hp)) => hp,
            None => netloc.as_str(),
        };
        if host_port.is_empty() {
            return Ok(Self {
                scheme,
                netloc,
                hostname: String::new(),
                port: None,
                path,
                query,
                fragment,
                has_userinfo,
            });
        }

        let (hostname, port) = if let Some(after_open) = host_port.strip_prefix('[') {
            let (ipv6_str, tail) = after_open.split_once(']').ok_or(ParsedHttpUrlError)?;
            if ipv6_str.is_empty() || ipv6_str.parse::<Ipv6Addr>().is_err() {
                return Err(ParsedHttpUrlError);
            }
            let parsed_port = if tail.is_empty() {
                None
            } else if let Some(port_str) = tail.strip_prefix(':') {
                if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(ParsedHttpUrlError);
                }
                Some(port_str.parse::<u16>().map_err(|_| ParsedHttpUrlError)?)
            } else {
                return Err(ParsedHttpUrlError);
            };
            (ipv6_str.to_ascii_lowercase(), parsed_port)
        } else {
            if host_port.contains('[') || host_port.contains(']') {
                return Err(ParsedHttpUrlError);
            }
            match host_port.split_once(':') {
                Some((h, port_str)) => {
                    if h.is_empty()
                        || port_str.contains(':')
                        || port_str.is_empty()
                        || !port_str.bytes().all(|b| b.is_ascii_digit())
                    {
                        return Err(ParsedHttpUrlError);
                    }
                    let p = port_str.parse::<u16>().map_err(|_| ParsedHttpUrlError)?;
                    (h.to_ascii_lowercase(), Some(p))
                }
                None => (host_port.to_ascii_lowercase(), None),
            }
        };

        Ok(Self {
            scheme,
            netloc,
            hostname,
            port,
            path,
            query,
            fragment,
            has_userinfo,
        })
    }

    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.netloc)
    }

    pub fn to_url_with_query(&self, query: &str) -> String {
        let mut out = format!("{}://{}{}", self.scheme, self.netloc, self.path);
        if !query.is_empty() {
            out.push('?');
            out.push_str(query);
        }
        if !self.fragment.is_empty() {
            out.push('#');
            out.push_str(&self.fragment);
        }
        out
    }
}

fn is_loopback_hostname(hostname: &str) -> bool {
    matches!(hostname, "localhost" | "127.0.0.1" | "::1")
}

/// Validate ntfy / Bark server URLs (`channels.py::valid_url`).
pub fn valid_url(value: &str, allow_path: bool) -> NotificationResult<String> {
    if value.chars().any(|c| (c as u32) < 33 || (c as u32) == 127) {
        return Err(NotificationError::Validation(
            "请输入完整的 HTTP/HTTPS 地址，不含账号、查询参数或片段".into(),
        ));
    }
    let parsed = ParsedHttpUrl::parse(value).map_err(|_| {
        NotificationError::Validation(
            "请输入完整的 HTTP/HTTPS 地址，不含账号、查询参数或片段".into(),
        )
    })?;
    if !matches!(parsed.scheme.as_str(), "http" | "https")
        || parsed.hostname.is_empty()
        || parsed.has_userinfo
        || parsed.port == Some(0)
        || !parsed.query.is_empty()
        || !parsed.fragment.is_empty()
        || (!allow_path && !matches!(parsed.path.as_str(), "" | "/"))
    {
        return Err(NotificationError::Validation(
            "请输入完整的 HTTP/HTTPS 地址，不含账号、查询参数或片段".into(),
        ));
    }
    if parsed.scheme == "http" && !is_loopback_hostname(&parsed.hostname) {
        return Err(NotificationError::Validation(
            "推送服务请使用 HTTPS；HTTP 仅用于本机测试".into(),
        ));
    }
    Ok(value.trim_end_matches('/').to_owned())
}

/// Validate Webhook URL (`channels.py::webhook_url`).
pub fn validate_webhook_url(value: &str) -> NotificationResult<String> {
    if value.len() > 4096 || value.chars().any(|c| (c as u32) < 33 || (c as u32) == 127) {
        return Err(NotificationError::field(
            "webhook-url",
            "Webhook 地址格式不正确",
        ));
    }
    let parsed = ParsedHttpUrl::parse(value)
        .map_err(|_| NotificationError::field("webhook-url", "Webhook 地址格式不正确"))?;
    if !matches!(parsed.scheme.as_str(), "http" | "https")
        || parsed.hostname.is_empty()
        || parsed.netloc.is_empty()
        || parsed.has_userinfo
        || !parsed.fragment.is_empty()
        || parsed.port == Some(0)
    {
        return Err(NotificationError::field(
            "webhook-url",
            "Webhook 地址格式不正确",
        ));
    }
    if parsed.scheme == "http" && !is_loopback_hostname(&parsed.hostname) {
        return Err(NotificationError::field(
            "webhook-url",
            "Webhook 请使用 HTTPS；HTTP 仅用于本机测试",
        ));
    }
    Ok(value.to_owned())
}

/// Validate Webhook custom headers (`channels.py::webhook_headers`).
pub fn validate_webhook_headers(value: &Value) -> NotificationResult<BTreeMap<String, String>> {
    let Some(obj) = value.as_object() else {
        return Err(NotificationError::field(
            "webhook-headers",
            "Webhook 请求头格式不正确",
        ));
    };
    if obj.len() > 32 {
        return Err(NotificationError::field(
            "webhook-headers",
            "Webhook 请求头格式不正确",
        ));
    }
    let mut result = BTreeMap::new();
    for (name, content_val) in obj {
        let Some(content) = content_val.as_str() else {
            return Err(NotificationError::field(
                "webhook-headers",
                "Webhook 请求头格式不正确",
            ));
        };
        let lower = name.to_ascii_lowercase();
        if !is_valid_header_token(name)
            || UNSAFE_WEBHOOK_HEADERS.contains(&lower.as_str())
            || lower.starts_with("proxy-")
            || lower.starts_with("sec-")
            || content.chars().count() > 2000
            || content
                .chars()
                .any(|c| (c as u32) < 32 || (c as u32) == 127)
        {
            return Err(NotificationError::field(
                "webhook-headers",
                "Webhook 请求头格式不正确",
            ));
        }
        result.insert(name.clone(), content.to_owned());
    }
    Ok(result)
}

fn is_valid_header_token(name: &str) -> bool {
    (1..=80).contains(&name.len())
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                        | b'-'
                )
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PlaceholderMatch {
    start: usize,
    end: usize,
    name: String,
}

fn find_webhook_placeholders(text: &str) -> Vec<PlaceholderMatch> {
    let mut matches = Vec::new();
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx + 4 <= bytes.len() {
        let Some(rel_open) = text[idx..].find("{{") else {
            break;
        };
        let open_pos = idx + rel_open;
        let inner_start = open_pos + 2;
        let tail = &text[inner_start..];
        let mut next_brace = None;
        for (offset, ch) in tail.char_indices() {
            if ch == '{' || ch == '}' {
                next_brace = Some((offset, ch));
                break;
            }
        }
        match next_brace {
            Some((offset, '}')) if tail[offset..].starts_with("}}") => {
                let raw_inner = &tail[..offset];
                let trimmed = raw_inner.trim();
                if !trimmed.is_empty() {
                    matches.push(PlaceholderMatch {
                        start: open_pos,
                        end: inner_start + offset + 2,
                        name: trimmed.to_owned(),
                    });
                    idx = inner_start + offset + 2;
                } else {
                    idx = inner_start + offset + 2;
                }
            }
            Some((offset, '{')) => {
                // Advance to the nested '{' so `{{{event}}}` matches `{{event}}` like regex.
                idx = inner_start + offset;
            }
            _ => {
                idx = inner_start;
            }
        }
    }
    matches
}

fn strip_webhook_placeholders(text: &str, matches: &[PlaceholderMatch]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for m in matches {
        out.push_str(&text[cursor..m.start]);
        cursor = m.end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn substitute_webhook_placeholders(
    text: &str,
    values: &BTreeMap<&str, String>,
) -> NotificationResult<String> {
    let matches = find_webhook_placeholders(text);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for m in &matches {
        let Some(replacement) = values.get(m.name.as_str()) else {
            return Err(NotificationError::field(
                "webhook-body-template",
                "Webhook 模板包含未知占位符",
            ));
        };
        out.push_str(&text[cursor..m.start]);
        out.push_str(replacement);
        cursor = m.end;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

/// Validate Webhook JSON body template (`channels.py::webhook_template`).
pub fn validate_webhook_template(value: &str) -> NotificationResult<String> {
    if value.len() > 16_384 {
        return Err(NotificationError::field(
            "webhook-body-template",
            "Webhook JSON 模板格式不正确",
        ));
    }
    let document: Value = serde_json::from_str(value).map_err(|err| {
        if err.to_string().contains("recursion limit") {
            NotificationError::field("webhook-body-template", "Webhook JSON 模板层级过深")
        } else {
            NotificationError::field("webhook-body-template", "Webhook JSON 模板格式不正确")
        }
    })?;

    fn check(item: &Value, depth: usize) -> NotificationResult<()> {
        if depth > 32 {
            return Err(NotificationError::field(
                "webhook-body-template",
                "Webhook JSON 模板层级过深",
            ));
        }
        match item {
            Value::Object(map) => {
                for (key, child) in map {
                    if key.contains("{{") || key.contains("}}") {
                        return Err(NotificationError::field(
                            "webhook-body-template",
                            "Webhook 占位符只能用于字符串值",
                        ));
                    }
                    check(child, depth + 1)?;
                }
            }
            Value::Array(items) => {
                for child in items {
                    check(child, depth + 1)?;
                }
            }
            Value::String(text) => {
                let matches = find_webhook_placeholders(text);
                for m in &matches {
                    if !WEBHOOK_FIELDS.contains(&m.name.as_str()) {
                        return Err(NotificationError::field(
                            "webhook-body-template",
                            "Webhook 模板包含未知占位符",
                        ));
                    }
                }
                let remainder = strip_webhook_placeholders(text, &matches);
                if remainder.contains("{{") || remainder.contains("}}") {
                    return Err(NotificationError::field(
                        "webhook-body-template",
                        "Webhook 模板占位符格式不正确",
                    ));
                }
            }
            Value::Number(num) => {
                if num.as_f64().is_some_and(|f| !f.is_finite()) {
                    return Err(NotificationError::field(
                        "webhook-body-template",
                        "Webhook JSON 模板格式不正确",
                    ));
                }
            }
            Value::Bool(_) | Value::Null => {}
        }
        Ok(())
    }

    check(&document, 0)?;
    Ok(value.to_owned())
}

pub fn webhook_templates() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("generic".into(), DEFAULT_WEBHOOK_TEMPLATE.into()),
        ("feishu".into(), FEISHU_WEBHOOK_TEMPLATE.into()),
        ("dingtalk".into(), DINGTALK_WEBHOOK_TEMPLATE.into()),
        ("discord".into(), DISCORD_WEBHOOK_TEMPLATE.into()),
        ("telegram".into(), TELEGRAM_WEBHOOK_TEMPLATE.into()),
    ])
}

pub fn webhook_template_for_provider(provider: &str) -> &'static str {
    match provider {
        "feishu" => FEISHU_WEBHOOK_TEMPLATE,
        "dingtalk" => DINGTALK_WEBHOOK_TEMPLATE,
        "discord" => DISCORD_WEBHOOK_TEMPLATE,
        "telegram" => TELEGRAM_WEBHOOK_TEMPLATE,
        _ => DEFAULT_WEBHOOK_TEMPLATE,
    }
}

/// Resolve Webhook provider (`channels.py::resolved_webhook_provider`).
pub fn resolved_webhook_provider(config: &Value) -> String {
    let provider = config
        .get("webhookProvider")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    if provider != "auto" {
        return provider.to_owned();
    }
    let url = config
        .get("webhookUrl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Ok(parsed) = ParsedHttpUrl::parse(url) else {
        return "generic".into();
    };
    if parsed.hostname == "open.feishu.cn" && parsed.path.starts_with("/open-apis/bot/v2/hook/") {
        return "feishu".into();
    }
    if parsed.hostname == "oapi.dingtalk.com" && parsed.path == "/robot/send" {
        return "dingtalk".into();
    }
    if matches!(parsed.hostname.as_str(), "discord.com" | "discordapp.com")
        && parsed.path.starts_with("/api/webhooks/")
    {
        return "discord".into();
    }
    if parsed.hostname == "api.telegram.org" && is_telegram_send_message_path(&parsed.path) {
        return "telegram".into();
    }
    "generic".into()
}

fn is_telegram_send_message_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/bot") else {
        return false;
    };
    let Some(token) = rest.strip_suffix("/sendMessage") else {
        return false;
    };
    !token.is_empty() && !token.contains('/')
}

pub fn effective_webhook_template(config: &Value) -> String {
    let template = config
        .get("webhookBodyTemplate")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_WEBHOOK_TEMPLATE);
    if template == DEFAULT_WEBHOOK_TEMPLATE {
        let provider = resolved_webhook_provider(config);
        webhook_template_for_provider(&provider).to_owned()
    } else {
        template.to_owned()
    }
}

/// Redacted Webhook snapshot for UI display; never exposes path, query, headers, or signing secret (`channels.py::visible_webhook`).
pub fn visible_webhook(config: &Value) -> Value {
    let url = config
        .get("webhookUrl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let origin = if url.is_empty() {
        String::new()
    } else {
        ParsedHttpUrl::parse(url)
            .map(|p| p.origin())
            .unwrap_or_default()
    };
    let has_headers = config
        .get("webhookHeaders")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let has_secret = config
        .get("webhookSignSecret")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let webhook_enabled = config
        .get("webhookEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let sign_enabled = config
        .get("webhookSignEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let provider = config
        .get("webhookProvider")
        .and_then(Value::as_str)
        .unwrap_or("auto");

    let mut visible = json!({
        "webhookEnabled": webhook_enabled,
        "webhookUrl": "",
        "hasWebhookUrl": !url.is_empty(),
        "webhookUrlDisplay": origin,
        "webhookHeaders": {},
        "hasWebhookHeaders": has_headers,
        "webhookProvider": provider,
        "webhookResolvedProvider": resolved_webhook_provider(config),
        "webhookSignEnabled": sign_enabled,
        "webhookSignSecret": "",
        "hasWebhookSignSecret": has_secret,
        "webhookTemplates": webhook_templates(),
        "webhookBodyTemplate": effective_webhook_template(config),
    });

    if let Some(endpoints) = config.get("webhookEndpoints").and_then(Value::as_array) {
        let mut rows = Vec::new();
        if !url.is_empty() || webhook_enabled {
            let mut legacy = visible.as_object().cloned().unwrap_or_default();
            legacy.insert("webhookId".into(), json!("legacy"));
            legacy.insert(
                "webhookName".into(),
                json!(
                    config
                        .get("webhookName")
                        .and_then(Value::as_str)
                        .unwrap_or(DEFAULT_WEBHOOK_NAME)
                ),
            );
            rows.push(Value::Object(legacy));
        }
        for row in endpoints {
            let mut item = visible_webhook(row)
                .as_object()
                .cloned()
                .unwrap_or_default();
            if let Some(id) = row.get("webhookId").and_then(Value::as_str) {
                item.insert("webhookId".into(), json!(id));
            }
            if let Some(name) = row.get("webhookName").and_then(Value::as_str) {
                item.insert("webhookName".into(), json!(name));
            }
            rows.push(Value::Object(item));
        }
        if let Some(map) = visible.as_object_mut() {
            map.insert("webhookEndpoints".into(), Value::Array(rows));
        }
    }

    visible
}

pub fn default_settings() -> Value {
    json!({
        "enabled": false,
        "server": DEFAULT_NTFY_SERVER,
        "topic": "",
        "token": "",
        "barkEnabled": false,
        "barkServer": DEFAULT_BARK_SERVER,
        "barkKey": "",
        "pushplusEnabled": false,
        "pushplusToken": "",
        "webhookEnabled": false,
        "webhookUrl": "",
        "webhookHeaders": {},
        "webhookProvider": "auto",
        "webhookSignEnabled": false,
        "webhookSignSecret": "",
        "webhookBodyTemplate": DEFAULT_WEBHOOK_TEMPLATE,
        "clickBase": "",
        "includeTitle": true,
        "includeAnswer": false,
        "addressEnabled": true,
        "addressName": "",
        "securityEnabled": true,
        "mobileEnabled": true,
        "mobileAppLinks": false,
        "webhookEndpoints": [],
        "webhookName": DEFAULT_WEBHOOK_NAME,
    })
}

/// Strict JSON reader for credentials/ledgers (`channels.py::read_json`).
pub fn read_json(path: &Path, default: Value) -> NotificationResult<Value> {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|err| NotificationError::Validation(format!("JSON 格式无效: {err}"))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(default),
        Err(err) => Err(NotificationError::Io(err.to_string())),
    }
}

/// Fault-tolerant reader for non-critical status JSON (`channels.py::read_status_json`).
pub fn read_status_json(path: &Path) -> Map<String, Value> {
    match read_json(path, Value::Object(Map::new())) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub fn write_json(path: &Path, value: &Value) -> NotificationResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| NotificationError::Io("目标路径缺少父目录".into()))?;
    fs::create_dir_all(parent).map_err(|e| NotificationError::Io(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }
    let mut named = tempfile::Builder::new()
        .prefix(".cmb-notif-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|e| NotificationError::Io(e.to_string()))?;
    let mut data = serde_json::to_string_pretty(value)
        .map_err(|e| NotificationError::Validation(e.to_string()))?;
    data.push('\n');
    named
        .write_all(data.as_bytes())
        .and_then(|_| named.as_file().sync_all())
        .map_err(|e| NotificationError::Io(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(named.path(), fs::Permissions::from_mode(0o600));
    }
    named
        .persist(path)
        .map_err(|e| NotificationError::Io(e.error.to_string()))?;
    Ok(())
}

pub fn settings(data_dir: &Path) -> NotificationResult<Value> {
    let mut base = default_settings().as_object().cloned().unwrap_or_default();
    let loaded = read_json(
        &data_dir.join("notifications.json"),
        Value::Object(Map::new()),
    )?;
    if let Some(obj) = loaded.as_object() {
        for (k, v) in obj {
            base.insert(k.clone(), v.clone());
        }
    }
    Ok(Value::Object(base))
}

/// Merge and validate Webhook configuration (`channels.py::merge_webhook_config`).
pub fn merge_webhook_config(
    prior: &Value,
    patch: &Value,
) -> NotificationResult<Map<String, Value>> {
    let defaults = default_settings();
    let Some(patch_obj) = patch.as_object() else {
        return Err(NotificationError::Validation(
            "Webhook 配置格式不正确".into(),
        ));
    };
    let mut result = Map::new();
    for key in WEBHOOK_CONFIG_FIELDS {
        let val = patch_obj
            .get(key)
            .or_else(|| prior.get(key))
            .or_else(|| defaults.get(key))
            .cloned()
            .unwrap_or(Value::Null);
        result.insert(key.to_owned(), val);
    }

    for bool_key in ["webhookEnabled", "webhookSignEnabled"] {
        if !result.get(bool_key).is_some_and(Value::is_boolean) {
            return Err(NotificationError::Validation("通知开关格式不正确".into()));
        }
    }

    let prior_template = prior
        .get("webhookBodyTemplate")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_WEBHOOK_TEMPLATE);
    if prior_template == DEFAULT_WEBHOOK_TEMPLATE
        && patch_obj.get("webhookBodyTemplate").and_then(Value::as_str)
            == Some(effective_webhook_template(prior).as_str())
    {
        result.insert(
            "webhookBodyTemplate".into(),
            Value::String(DEFAULT_WEBHOOK_TEMPLATE.into()),
        );
    }

    for flag in WEBHOOK_CLEAR_FIELDS {
        if let Some(v) = patch_obj.get(flag)
            && !v.is_boolean()
        {
            return Err(NotificationError::Validation(
                "Webhook 配置格式不正确".into(),
            ));
        }
    }

    if let Some(v) = patch_obj.get("webhookUrl")
        && !v.is_string()
    {
        return Err(NotificationError::field(
            "webhook-url",
            "Webhook 地址格式不正确",
        ));
    }
    if let Some(v) = patch_obj.get("webhookHeaders")
        && !v.is_object()
    {
        return Err(NotificationError::field(
            "webhook-headers",
            "Webhook 请求头格式不正确",
        ));
    }

    let prior_url = prior
        .get("webhookUrl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let new_url = if patch_obj
        .get("clearWebhookUrl")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        String::new()
    } else if let Some(raw_url) = patch_obj.get("webhookUrl").and_then(Value::as_str)
        && !raw_url.is_empty()
    {
        validate_webhook_url(raw_url)?
    } else {
        prior_url.to_owned()
    };
    let url_changed = new_url != prior_url;
    result.insert("webhookUrl".into(), Value::String(new_url.clone()));

    let provider = result
        .get("webhookProvider")
        .and_then(Value::as_str)
        .ok_or_else(|| NotificationError::field("webhook-provider", "Webhook 类型格式不正确"))?
        .to_owned();
    if !matches!(
        provider.as_str(),
        "auto" | "generic" | "feishu" | "dingtalk" | "discord" | "telegram"
    ) {
        return Err(NotificationError::field(
            "webhook-provider",
            "Webhook 类型格式不正确",
        ));
    }
    let prior_provider = prior
        .get("webhookProvider")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let provider_changed = provider != prior_provider;

    let Some(secret_str) = result.get("webhookSignSecret").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "webhook-sign-secret",
            "Webhook 签名密钥格式不正确",
        ));
    };
    if secret_str.chars().count() > 2000
        || secret_str
            .chars()
            .any(|c| (c as u32) < 33 || (c as u32) == 127)
    {
        return Err(NotificationError::field(
            "webhook-sign-secret",
            "Webhook 签名密钥格式不正确",
        ));
    }

    let incoming_secret_non_empty = patch_obj
        .get("webhookSignSecret")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let final_secret = if incoming_secret_non_empty {
        secret_str.to_owned()
    } else if patch_obj
        .get("clearWebhookSignSecret")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || url_changed
        || provider_changed
    {
        String::new()
    } else {
        prior
            .get("webhookSignSecret")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    result.insert(
        "webhookSignSecret".into(),
        Value::String(final_secret.clone()),
    );

    let result_val = Value::Object(result.clone());
    let resolved_provider = resolved_webhook_provider(&result_val);
    let sign_enabled = result
        .get("webhookSignEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if sign_enabled {
        if !matches!(resolved_provider.as_str(), "feishu" | "dingtalk") {
            return Err(NotificationError::field(
                "webhook-sign-enabled",
                "签名仅支持飞书和钉钉 Webhook",
            ));
        }
        if final_secret.is_empty() {
            return Err(NotificationError::field(
                "webhook-sign-secret",
                "开启签名前请填写密钥；更换地址或类型后需重新填写",
            ));
        }
    }

    let incoming_headers_non_empty = patch_obj
        .get("webhookHeaders")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let headers_val = if patch_obj
        .get("clearWebhookHeaders")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        json!({})
    } else if incoming_headers_non_empty {
        let checked = validate_webhook_headers(&patch_obj["webhookHeaders"])?;
        serde_json::to_value(checked).unwrap_or_else(|_| json!({}))
    } else if url_changed {
        json!({})
    } else {
        prior
            .get("webhookHeaders")
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    let checked_headers = validate_webhook_headers(&headers_val)?;
    result.insert(
        "webhookHeaders".into(),
        serde_json::to_value(checked_headers).unwrap_or_else(|_| json!({})),
    );

    let raw_template = result
        .get("webhookBodyTemplate")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            NotificationError::field("webhook-body-template", "Webhook JSON 模板格式不正确")
        })?;
    let validated_template = validate_webhook_template(raw_template)?;
    result.insert(
        "webhookBodyTemplate".into(),
        Value::String(validated_template),
    );

    let check_val = Value::Object(result.clone());
    if sign_enabled && resolved_provider == "feishu" {
        let eff = effective_webhook_template(&check_val);
        let parsed_tpl: Value = serde_json::from_str(&eff).map_err(|_| {
            NotificationError::field("webhook-body-template", "Webhook JSON 模板格式不正确")
        })?;
        let Some(obj) = parsed_tpl.as_object() else {
            return Err(NotificationError::field(
                "webhook-body-template",
                "签名消息不能自行设置 timestamp 或 sign",
            ));
        };
        if obj.contains_key("timestamp") || obj.contains_key("sign") {
            return Err(NotificationError::field(
                "webhook-body-template",
                "签名消息不能自行设置 timestamp 或 sign",
            ));
        }
    }

    let webhook_enabled = result
        .get("webhookEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if webhook_enabled && new_url.is_empty() {
        return Err(NotificationError::field(
            "webhook-url",
            "开启 Webhook 前请填写地址",
        ));
    }

    Ok(result)
}

/// Validate and persist notification settings (`channels.py::save_settings`).
pub fn save_settings(data_dir: &Path, patch: &Value) -> NotificationResult<Value> {
    let Some(patch_obj) = patch.as_object() else {
        return Err(NotificationError::Validation("通知配置格式不正确".into()));
    };
    let prior = settings(data_dir)?;
    let defaults = default_settings();
    let default_keys = defaults.as_object().unwrap();

    let mut result = prior.as_object().cloned().unwrap_or_default();
    for (k, v) in patch_obj {
        if default_keys.contains_key(k) && k != "webhookEndpoints" && k != "webhookName" {
            result.insert(k.clone(), v.clone());
        }
    }

    let server_str = value_to_cow_str(result.get("server"));
    let validated_server = valid_url(&server_str, true)
        .map_err(|e| NotificationError::field("ntfy-server", e.to_string()))?;
    result.insert("server".into(), Value::String(validated_server.clone()));

    let bark_server_str = value_to_cow_str(result.get("barkServer"));
    let validated_bark_server = valid_url(&bark_server_str, true)
        .map_err(|e| NotificationError::field("bark-server", e.to_string()))?;
    result.insert(
        "barkServer".into(),
        Value::String(validated_bark_server.clone()),
    );

    for key in [
        "enabled",
        "barkEnabled",
        "pushplusEnabled",
        "webhookEnabled",
        "webhookSignEnabled",
        "includeTitle",
        "includeAnswer",
        "addressEnabled",
        "securityEnabled",
        "mobileEnabled",
        "mobileAppLinks",
    ] {
        if !result.get(key).is_some_and(Value::is_boolean) {
            return Err(NotificationError::Validation("通知开关格式不正确".into()));
        }
    }

    let Some(address_name) = result.get("addressName").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "address-name",
            "网关名称应为不超过 80 字的单行文本",
        ));
    };
    if address_name.chars().count() > 80 || address_name.chars().any(|c| !is_python_printable(c)) {
        return Err(NotificationError::field(
            "address-name",
            "网关名称应为不超过 80 字的单行文本",
        ));
    }

    let Some(topic) = result.get("topic").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "ntfy-topic",
            "ntfy 主题只允许 1–64 位字母、数字、下划线和短横线",
        ));
    };
    if !topic.is_empty()
        && (!(1..=64).contains(&topic.len())
            || !topic
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    {
        return Err(NotificationError::field(
            "ntfy-topic",
            "ntfy 主题只允许 1–64 位字母、数字、下划线和短横线",
        ));
    }
    if result["enabled"].as_bool() == Some(true) && topic.is_empty() {
        return Err(NotificationError::field(
            "ntfy-topic",
            "开启通知前请填写 ntfy 主题",
        ));
    }

    let Some(click_base) = result.get("clickBase").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "click-base",
            "通知跳转地址格式不正确",
        ));
    };
    if !click_base.is_empty() {
        let parsed = ParsedHttpUrl::parse(click_base)
            .map_err(|_| NotificationError::field("click-base", "通知跳转地址格式不正确"))?;
        if !matches!(parsed.scheme.as_str(), "http" | "https")
            || parsed.hostname.is_empty()
            || parsed.has_userinfo
            || parsed.port == Some(0)
            || !parsed.query.is_empty()
            || !parsed.fragment.is_empty()
        {
            return Err(NotificationError::field(
                "click-base",
                "通知跳转地址格式不正确",
            ));
        }
        result.insert(
            "clickBase".into(),
            Value::String(click_base.trim_end_matches('/').to_owned()),
        );
    }

    let Some(token) = result.get("token").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "ntfy-token",
            "ntfy Token 格式不正确",
        ));
    };
    if token.chars().count() > 2000 || token.contains('\n') || token.contains('\r') {
        return Err(NotificationError::field(
            "ntfy-token",
            "ntfy Token 格式不正确",
        ));
    }
    let incoming_token_non_empty = patch_obj
        .get("token")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !incoming_token_non_empty {
        let prior_server = prior
            .get("server")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_NTFY_SERVER);
        let clear_token = patch_obj
            .get("clearToken")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let preserved = if clear_token || validated_server != prior_server {
            ""
        } else {
            prior
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        result.insert("token".into(), Value::String(preserved.to_owned()));
    }

    let Some(bark_key) = result.get("barkKey").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "bark-key",
            "Bark Device Key 格式不正确，请仅填写密钥，不要粘贴完整推送地址",
        ));
    };
    if bark_key.chars().count() > 2000
        || bark_key
            .chars()
            .any(|c| !is_python_printable(c) || c.is_whitespace() || matches!(c, '/' | '?' | '#'))
    {
        return Err(NotificationError::field(
            "bark-key",
            "Bark Device Key 格式不正确，请仅填写密钥，不要粘贴完整推送地址",
        ));
    }
    let incoming_bark_non_empty = patch_obj
        .get("barkKey")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let final_bark_key = if incoming_bark_non_empty {
        bark_key.to_owned()
    } else {
        let prior_bark_server = prior
            .get("barkServer")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_BARK_SERVER);
        let clear_bark = patch_obj
            .get("clearBarkKey")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if clear_bark || validated_bark_server != prior_bark_server {
            String::new()
        } else {
            prior
                .get("barkKey")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        }
    };
    if result["barkEnabled"].as_bool() == Some(true) && final_bark_key.is_empty() {
        return Err(NotificationError::field(
            "bark-key",
            "开启 Bark 前请填写 Device Key；更换服务地址后需重新填写",
        ));
    }
    result.insert("barkKey".into(), Value::String(final_bark_key));

    if let Some(clear_pp) = patch_obj.get("clearPushplusToken")
        && !clear_pp.is_boolean()
    {
        return Err(NotificationError::Validation(
            "PushPlus 配置格式不正确".into(),
        ));
    }
    let Some(pp_token) = result.get("pushplusToken").and_then(Value::as_str) else {
        return Err(NotificationError::field(
            "pushplus-token",
            "PushPlus Token 格式不正确",
        ));
    };
    if pp_token.chars().count() > 2000
        || pp_token
            .chars()
            .any(|c| !is_python_printable(c) || c.is_whitespace())
    {
        return Err(NotificationError::field(
            "pushplus-token",
            "PushPlus Token 格式不正确",
        ));
    }
    let incoming_pp_non_empty = patch_obj
        .get("pushplusToken")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let final_pp_token = if incoming_pp_non_empty {
        pp_token.to_owned()
    } else if patch_obj
        .get("clearPushplusToken")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        String::new()
    } else {
        prior
            .get("pushplusToken")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    if result["pushplusEnabled"].as_bool() == Some(true) && final_pp_token.is_empty() {
        return Err(NotificationError::field(
            "pushplus-token",
            "开启 PushPlus 前请填写 Token",
        ));
    }
    result.insert("pushplusToken".into(), Value::String(final_pp_token));

    let merged_webhook = merge_webhook_config(&prior, patch)?;
    for (k, v) in merged_webhook {
        result.insert(k, v);
    }

    let final_value = Value::Object(result);
    write_json(&data_dir.join("notifications.json"), &final_value)?;
    Ok(final_value)
}

fn value_to_cow_str(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn is_python_printable(ch: char) -> bool {
    if ch.is_control() {
        return false;
    }
    if ch == ' ' {
        return true;
    }
    !ch.is_whitespace()
}

pub fn webhook_config<'a>(config: &'a Value, webhook_id: &str) -> NotificationResult<&'a Value> {
    if webhook_id == "legacy" {
        return Ok(config);
    }
    if let Some(rows) = config.get("webhookEndpoints").and_then(Value::as_array) {
        for row in rows {
            if row.get("webhookId").and_then(Value::as_str) == Some(webhook_id) {
                return Ok(row);
            }
        }
    }
    Err(NotificationError::field(
        "webhook-id",
        "Webhook 不存在，请刷新列表",
    ))
}

pub fn webhook_channel_config<'a>(
    config: &'a Value,
    channel: &str,
) -> NotificationResult<&'a Value> {
    let webhook_id = channel.strip_prefix("webhook:").unwrap_or("legacy");
    webhook_config(config, webhook_id)
}

/// Upsert or delete named/legacy Webhook endpoints (`channels.py::save_webhook_endpoint`).
pub fn save_webhook_endpoint(
    data_dir: &Path,
    value: &Value,
) -> NotificationResult<(Value, String)> {
    let Some(obj) = value.as_object() else {
        return Err(NotificationError::Validation(
            "Webhook 配置格式不正确".into(),
        ));
    };
    let Some(action) = obj.get("action").and_then(Value::as_str) else {
        return Err(NotificationError::Validation(
            "Webhook 配置格式不正确".into(),
        ));
    };
    if !matches!(action, "upsert" | "delete") {
        return Err(NotificationError::Validation(
            "Webhook 配置格式不正确".into(),
        ));
    }
    for key in obj.keys() {
        let allowed = matches!(key.as_str(), "action" | "webhookId" | "webhookName")
            || WEBHOOK_CONFIG_FIELDS.contains(&key.as_str())
            || WEBHOOK_CLEAR_FIELDS.contains(&key.as_str());
        if !allowed {
            return Err(NotificationError::Validation(
                "Webhook 配置格式不正确".into(),
            ));
        }
    }

    let mut config = settings(data_dir)?;
    let defaults = default_settings();
    let rows = config
        .get("webhookEndpoints")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let selected = if action == "delete" {
        if obj.len() != 2 || !obj.contains_key("webhookId") {
            return Err(NotificationError::Validation(
                "Webhook 删除请求格式不正确".into(),
            ));
        }
        let Some(webhook_id) = obj.get("webhookId").and_then(Value::as_str) else {
            return Err(NotificationError::field("webhook-id", "Webhook 标识无效"));
        };
        let _ = webhook_config(&config, webhook_id)?;
        let cfg_map = config.as_object_mut().unwrap();
        if webhook_id == "legacy" {
            for key in WEBHOOK_CONFIG_FIELDS {
                cfg_map.insert(key.to_owned(), defaults[key].clone());
            }
            cfg_map.insert("webhookName".into(), json!(DEFAULT_WEBHOOK_NAME));
        } else {
            let remaining: Vec<Value> = rows
                .into_iter()
                .filter(|r| r.get("webhookId").and_then(Value::as_str) != Some(webhook_id))
                .collect();
            cfg_map.insert("webhookEndpoints".into(), Value::Array(remaining));
        }
        let has_legacy = config
            .get("webhookUrl")
            .and_then(Value::as_str)
            .is_some_and(|u| !u.is_empty())
            || config
                .get("webhookEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if has_legacy {
            "legacy".into()
        } else {
            config
                .get("webhookEndpoints")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|r| r.get("webhookId"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        }
    } else {
        let raw_id = obj.get("webhookId");
        let creating = raw_id.is_none() || raw_id == Some(&Value::Null);
        let (webhook_id, prior_endpoint) = if creating {
            if rows.len() >= 20 {
                return Err(NotificationError::Validation(
                    "最多配置 20 个额外 Webhook".into(),
                ));
            }
            let mut default_prior = Map::new();
            for key in WEBHOOK_CONFIG_FIELDS {
                default_prior.insert(key.to_owned(), defaults[key].clone());
            }
            (
                generate_random_hex_id(&config, rows.len()),
                Value::Object(default_prior),
            )
        } else {
            let Some(id_str) = raw_id.and_then(Value::as_str) else {
                return Err(NotificationError::field("webhook-id", "Webhook 标识无效"));
            };
            (id_str.to_owned(), webhook_config(&config, id_str)?.clone())
        };

        let fallback_name = if webhook_id == "legacy" {
            DEFAULT_WEBHOOK_NAME
        } else {
            ""
        };
        let name_val = obj
            .get("webhookName")
            .or_else(|| prior_endpoint.get("webhookName"));
        let name_str = match name_val {
            Some(Value::String(s)) => s.as_str(),
            None => fallback_name,
            _ => {
                return Err(NotificationError::field(
                    "webhook-name",
                    "Webhook 名称应为不超过 80 字的单行文本",
                ));
            }
        };
        if name_str.trim().is_empty()
            || name_str.chars().count() > 80
            || name_str.chars().any(|c| !is_python_printable(c))
        {
            return Err(NotificationError::field(
                "webhook-name",
                "Webhook 名称应为不超过 80 字的单行文本",
            ));
        }

        let mut merged = merge_webhook_config(&prior_endpoint, value)?;
        merged.insert("webhookId".into(), Value::String(webhook_id.clone()));
        merged.insert(
            "webhookName".into(),
            Value::String(name_str.trim().to_owned()),
        );
        let updated = Value::Object(merged);

        let cfg_map = config.as_object_mut().unwrap();
        if webhook_id == "legacy" {
            for key in WEBHOOK_CONFIG_FIELDS {
                cfg_map.insert(key.to_owned(), updated[key].clone());
            }
            cfg_map.insert("webhookName".into(), updated["webhookName"].clone());
        } else if creating {
            let mut next_rows = rows;
            next_rows.push(updated);
            cfg_map.insert("webhookEndpoints".into(), Value::Array(next_rows));
        } else {
            let next_rows: Vec<Value> = rows
                .into_iter()
                .map(|r| {
                    if r.get("webhookId").and_then(Value::as_str) == Some(webhook_id.as_str()) {
                        updated.clone()
                    } else {
                        r
                    }
                })
                .collect();
            cfg_map.insert("webhookEndpoints".into(), Value::Array(next_rows));
        }
        webhook_id
    };

    write_json(&data_dir.join("notifications.json"), &config)?;
    Ok((config, selected))
}

fn generate_random_hex_id(seed_config: &Value, salt: usize) -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(seed_config.to_string().as_bytes());
    hasher.update(salt.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(nanos.to_le_bytes());
    hex::encode(hasher.finalize())[..32].to_owned()
}

pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().into()
}

/// Compute Feishu custom bot HMAC-SHA256 signature (`key = "{timestamp_secs}\n{secret}"`, `msg = b""`).
pub fn feishu_signature(timestamp_secs: i64, secret: &str) -> (String, String) {
    let ts = timestamp_secs.to_string();
    let key = format!("{ts}\n{secret}");
    let sign = BASE64.encode(hmac_sha256(key.as_bytes(), b""));
    (ts, sign)
}

/// Compute DingTalk custom bot HMAC-SHA256 signature (`key = secret`, `msg = "{timestamp_ms}\n{secret}"`).
pub fn dingtalk_signature(timestamp_millis: i64, secret: &str) -> (String, String) {
    let ts = timestamp_millis.to_string();
    let message = format!("{ts}\n{secret}");
    let sign = BASE64.encode(hmac_sha256(secret.as_bytes(), message.as_bytes()));
    (ts, sign)
}

pub fn parse_query_pairs(query: &str) -> Vec<(String, String)> {
    if query.is_empty() {
        return Vec::new();
    }
    query
        .split('&')
        .map(|part| match part.split_once('=') {
            Some((k, v)) => (percent_decode_form(k), percent_decode_form(v)),
            None => (percent_decode_form(part), String::new()),
        })
        .collect()
}

pub fn encode_query_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode_form(k), percent_encode_form(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_decode_form(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_form(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn percent_encode_path_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedHttpRequest {
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub provider: String,
    pub bypass_system_proxy: bool,
}

#[derive(Clone, Debug)]
pub struct WebhookContext<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub click: &'a str,
    pub event: &'a str,
    pub event_id: &'a str,
    pub session_name: &'a str,
    pub client: &'a str,
    pub host: &'a str,
    pub count: usize,
    pub now_millis: i64,
}

impl<'a> Default for WebhookContext<'a> {
    fn default() -> Self {
        Self {
            title: "",
            body: "",
            click: "",
            event: "test",
            event_id: "",
            session_name: "",
            client: "",
            host: "",
            count: 1,
            now_millis: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
        }
    }
}

pub fn build_test_request(
    config: &Value,
    channel: &str,
    webhook_id: Option<&Value>,
) -> NotificationResult<PreparedHttpRequest> {
    if channel != "webhook" && webhook_id.is_some() {
        return Err(NotificationError::Validation(
            "Webhook 标识只适用于 Webhook 测试".into(),
        ));
    }
    let title = "Codex 手机通知测试";
    match channel {
        "ntfy" => build_ntfy_request(config, title, "收到这条消息表示 ntfy 通道已连通。", ""),
        "bark" => build_bark_request(config, title, "收到这条消息表示 Bark 通道已连通。", ""),
        "pushplus" => {
            build_pushplus_request(config, title, "收到这条消息表示 PushPlus 通道已连通。", "")
        }
        "webhook" => {
            let id = match webhook_id {
                None => "legacy",
                Some(Value::String(id)) if !id.is_empty() => id,
                Some(_) => return Err(NotificationError::field("webhook-id", "Webhook 标识无效")),
            };
            build_webhook_request(
                webhook_config(config, id)?,
                &WebhookContext {
                    title,
                    body: "收到这条消息表示 Webhook 通道已连通。",
                    ..WebhookContext::default()
                },
            )
        }
        _ => Err(NotificationError::Validation("未知通知通道".into())),
    }
}

pub fn validate_delivery_response(
    provider: &str,
    status: u16,
    body: &[u8],
) -> NotificationResult<()> {
    match provider {
        "ntfy" if (200..300).contains(&status) => Ok(()),
        "ntfy" => Err(NotificationError::Delivery(
            "ntfy 未接受通知，请检查服务地址、主题和网络".into(),
        )),
        "bark" => validate_bark_response(status, body),
        "pushplus" => validate_pushplus_response(status, body),
        _ => validate_webhook_response(provider, status, body),
    }
}

/// Build an ntfy outbound request without executing network I/O (`channels.py::publish`).
pub fn build_ntfy_request(
    config: &Value,
    title: &str,
    body: &str,
    click: &str,
) -> NotificationResult<PreparedHttpRequest> {
    let topic = config
        .get("topic")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if topic.is_empty() {
        return Err(NotificationError::Validation(
            "请先配置 ntfy 服务和主题".into(),
        ));
    }
    let server = valid_url(
        config
            .get("server")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_NTFY_SERVER),
        true,
    )?;
    let mut payload = json!({
        "topic": topic,
        "title": title,
        "message": body,
        "tags": ["bell"],
        "priority": 3,
    });
    if !click.is_empty() {
        payload["click"] = json!(click);
    }
    let mut headers = BTreeMap::from([("Content-Type".into(), "application/json".into())]);
    if let Some(token) = config.get("token").and_then(Value::as_str)
        && !token.is_empty()
    {
        headers.insert("Authorization".into(), format!("Bearer {token}"));
    }
    let parsed = ParsedHttpUrl::parse(&server).ok();
    Ok(PreparedHttpRequest {
        url: format!("{server}/"),
        headers,
        body: serde_json::to_vec(&payload).unwrap_or_default(),
        provider: "ntfy".into(),
        bypass_system_proxy: parsed.is_some_and(|p| is_loopback_hostname(&p.hostname)),
    })
}

/// Build a Bark outbound request without executing network I/O (`channels.py::publish_bark`).
pub fn build_bark_request(
    config: &Value,
    title: &str,
    body: &str,
    click: &str,
) -> NotificationResult<PreparedHttpRequest> {
    let bark_key = config
        .get("barkKey")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if bark_key.is_empty() {
        return Err(NotificationError::Validation(
            "请先配置 Bark 服务和 Device Key".into(),
        ));
    }
    let server = valid_url(
        config
            .get("barkServer")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_BARK_SERVER),
        true,
    )?;
    let mut payload = json!({
        "device_key": bark_key,
        "title": title,
        "body": body,
        "group": "Codex Mobile Bridge",
    });
    if !click.is_empty() {
        payload["url"] = json!(click);
    }
    let bypass_system_proxy =
        ParsedHttpUrl::parse(&server).is_ok_and(|p| is_loopback_hostname(&p.hostname));
    Ok(PreparedHttpRequest {
        url: format!("{server}/push"),
        headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
        body: serde_json::to_vec(&payload).unwrap_or_default(),
        provider: "bark".into(),
        bypass_system_proxy,
    })
}

/// Validate Bark HTTP response without leaking the device key (`channels.py::publish_bark`).
pub fn validate_bark_response(status: u16, body: &[u8]) -> NotificationResult<()> {
    if (200..300).contains(&status)
        && body.len() <= 65_536
        && let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(body)
        && obj.get("code").and_then(Value::as_i64) == Some(200)
    {
        return Ok(());
    }
    Err(NotificationError::Delivery(
        "Bark 未接受通知，请检查服务地址、Device Key 和网络".into(),
    ))
}

/// Build a PushPlus outbound request without executing network I/O (`channels.py::publish_pushplus`).
pub fn build_pushplus_request(
    config: &Value,
    title: &str,
    body: &str,
    click: &str,
) -> NotificationResult<PreparedHttpRequest> {
    let token = config
        .get("pushplusToken")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if token.is_empty() {
        return Err(NotificationError::Validation(
            "请先配置 PushPlus Token".into(),
        ));
    }
    let content = if click.is_empty() {
        body.to_owned()
    } else {
        format!("{body}\n\n{click}")
    };
    let payload = json!({
        "token": token,
        "title": title,
        "content": content,
        "template": "txt",
    });
    Ok(PreparedHttpRequest {
        url: PUSHPLUS_ENDPOINT.into(),
        headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
        body: serde_json::to_vec(&payload).unwrap_or_default(),
        provider: "pushplus".into(),
        bypass_system_proxy: false,
    })
}

pub fn validate_pushplus_response(status: u16, body: &[u8]) -> NotificationResult<()> {
    if (200..300).contains(&status)
        && body.len() <= 65_536
        && let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(body)
        && obj.get("code").and_then(Value::as_i64) == Some(200)
    {
        return Ok(());
    }
    Err(NotificationError::Delivery(
        "PushPlus 未接受通知，请检查 Token 和网络".into(),
    ))
}

/// Render, sign, and validate a Webhook request payload & URL without sending network traffic (`channels.py::publish_webhook`).
pub fn build_webhook_request(
    config: &Value,
    ctx: &WebhookContext<'_>,
) -> NotificationResult<PreparedHttpRequest> {
    let mut url = validate_webhook_url(
        config
            .get("webhookUrl")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )?;
    let provider = resolved_webhook_provider(config);
    let event_id = if ctx.event_id.is_empty() {
        generate_random_hex_id(config, ctx.count)
    } else {
        ctx.event_id.to_owned()
    };
    let values: BTreeMap<&str, String> = BTreeMap::from([
        ("event", ctx.event.to_owned()),
        ("event_id", event_id),
        ("title", ctx.title.to_owned()),
        ("body", ctx.body.to_owned()),
        ("session_name", ctx.session_name.to_owned()),
        ("url", ctx.click.to_owned()),
        ("client", ctx.client.to_owned()),
        ("host", ctx.host.to_owned()),
        ("count", ctx.count.to_string()),
    ]);

    let template_text = validate_webhook_template(&effective_webhook_template(config))?;
    let template_ast: Value = serde_json::from_str(&template_text).map_err(|_| {
        NotificationError::field("webhook-body-template", "Webhook JSON 模板格式不正确")
    })?;

    fn render(item: &Value, values: &BTreeMap<&str, String>) -> NotificationResult<Value> {
        match item {
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (k, child) in map {
                    out.insert(k.clone(), render(child, values)?);
                }
                Ok(Value::Object(out))
            }
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for child in items {
                    out.push(render(child, values)?);
                }
                Ok(Value::Array(out))
            }
            Value::String(text) => Ok(Value::String(substitute_webhook_placeholders(
                text, values,
            )?)),
            other => Ok(other.clone()),
        }
    }

    let mut document = render(&template_ast, &values)?;

    if provider == "telegram" {
        let valid_chat_id = match document.get("chat_id") {
            Some(Value::String(s)) => !s.trim().is_empty(),
            Some(Value::Number(n)) => n.as_i64().is_some() || n.as_u64().is_some(),
            _ => false,
        };
        let Some(text) = document.get("text").and_then(Value::as_str) else {
            return Err(NotificationError::Delivery(
                "Telegram 请在 JSON 模板中填写 chat_id 和 text".into(),
            ));
        };
        if !document.is_object() || !valid_chat_id {
            return Err(NotificationError::Delivery(
                "Telegram 请在 JSON 模板中填写 chat_id 和 text".into(),
            ));
        }
        if text.chars().count() > 4096 {
            return Err(NotificationError::Delivery(
                "Telegram 消息超过 4096 字".into(),
            ));
        }
    }

    if provider == "discord" {
        let Some(obj) = document.as_object() else {
            return Err(NotificationError::Delivery(
                "Discord JSON 模板格式不正确".into(),
            ));
        };
        if let Some(content_val) = obj.get("content") {
            let Some(content_str) = content_val.as_str() else {
                return Err(NotificationError::Delivery(
                    "Discord JSON 模板格式不正确".into(),
                ));
            };
            if content_str.chars().count() > 2000 {
                return Err(NotificationError::Delivery(
                    "Discord 消息超过 2000 字".into(),
                ));
            }
        }
    }

    if config
        .get("webhookSignEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let secret = config
            .get("webhookSignSecret")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(provider.as_str(), "feishu" | "dingtalk") || secret.is_empty() {
            return Err(NotificationError::Delivery(
                "Webhook 签名配置不完整，请检查类型和密钥".into(),
            ));
        }
        if provider == "feishu" {
            let Some(obj) = document.as_object_mut() else {
                return Err(NotificationError::Delivery(
                    "签名消息不能自行设置 timestamp 或 sign".into(),
                ));
            };
            if obj.contains_key("timestamp") || obj.contains_key("sign") {
                return Err(NotificationError::Delivery(
                    "签名消息不能自行设置 timestamp 或 sign".into(),
                ));
            }
            let (ts, sign) = feishu_signature(ctx.now_millis / 1000, secret);
            obj.insert("timestamp".into(), Value::String(ts));
            obj.insert("sign".into(), Value::String(sign));
        } else {
            let (ts, sign) = dingtalk_signature(ctx.now_millis, secret);
            let parsed = ParsedHttpUrl::parse(&url)
                .map_err(|_| NotificationError::field("webhook-url", "Webhook 地址格式不正确"))?;
            let mut query_pairs: Vec<(String, String)> = parse_query_pairs(&parsed.query)
                .into_iter()
                .filter(|(k, _)| !matches!(k.as_str(), "timestamp" | "sign"))
                .collect();
            query_pairs.push(("timestamp".into(), ts));
            query_pairs.push(("sign".into(), sign));
            url = parsed.to_url_with_query(&encode_query_pairs(&query_pairs));
        }
    }

    if provider == "discord" {
        let parsed = ParsedHttpUrl::parse(&url)
            .map_err(|_| NotificationError::field("webhook-url", "Webhook 地址格式不正确"))?;
        let mut query_pairs: Vec<(String, String)> = parse_query_pairs(&parsed.query)
            .into_iter()
            .filter(|(k, _)| k != "wait")
            .collect();
        query_pairs.push(("wait".into(), "true".into()));
        url = parsed.to_url_with_query(&encode_query_pairs(&query_pairs));
    }

    let payload =
        serde_json::to_vec(&document).map_err(|e| NotificationError::Delivery(e.to_string()))?;
    let limit = if provider == "feishu" {
        20 * 1024
    } else {
        65_536
    };
    if payload.len() > limit {
        return Err(NotificationError::Delivery(
            if provider == "feishu" {
                "飞书消息过长"
            } else {
                "Webhook 消息过长"
            }
            .into(),
        ));
    }

    let mut headers = BTreeMap::from([("Content-Type".into(), "application/json".into())]);
    let empty_headers = json!({});
    let custom_headers =
        validate_webhook_headers(config.get("webhookHeaders").unwrap_or(&empty_headers))?;
    for (k, v) in custom_headers {
        headers.insert(k, v);
    }

    let bypass_system_proxy =
        ParsedHttpUrl::parse(&url).is_ok_and(|p| is_loopback_hostname(&p.hostname));

    Ok(PreparedHttpRequest {
        url,
        headers,
        body: payload,
        provider,
        bypass_system_proxy,
    })
}

fn provider_display_name(provider: &str) -> &'static str {
    match provider {
        "feishu" => "飞书",
        "dingtalk" => "钉钉",
        "discord" => "Discord",
        "telegram" => "Telegram",
        _ => "Webhook",
    }
}

/// Validate Webhook HTTP status & body without echoing upstream secrets or response payloads (`channels.py::publish_webhook`).
pub fn validate_webhook_response(
    provider: &str,
    status: u16,
    body: &[u8],
) -> NotificationResult<()> {
    if provider == "generic" {
        if (200..300).contains(&status) {
            return Ok(());
        }
        return Err(NotificationError::Delivery(
            "Webhook 未接受通知，请检查地址、认证和网络".into(),
        ));
    }

    let label = provider_display_name(provider);
    let status_ok = if matches!(provider, "feishu" | "dingtalk" | "telegram") {
        status == 200
    } else {
        (200..300).contains(&status)
    };
    if !status_ok {
        return Err(NotificationError::Delivery(format!(
            "{label}未接受通知（HTTP {status}）"
        )));
    }
    if body.len() > 65_536 {
        return Err(NotificationError::Delivery(format!(
            "{label}响应格式不正确"
        )));
    }
    let Ok(Value::Object(result)) = serde_json::from_slice::<Value>(body) else {
        return Err(NotificationError::Delivery(format!(
            "{label}响应格式不正确"
        )));
    };

    match provider {
        "feishu" => {
            let code_val = result.get("code").or_else(|| result.get("StatusCode"));
            let Some(code) = code_val.and_then(strict_json_i64) else {
                return Err(NotificationError::Delivery("飞书响应格式不正确".into()));
            };
            if code != 0 {
                let reason = match code {
                    9499 | 19002 => "消息格式错误",
                    19021 => "签名或时间无效",
                    19022 => "IP 不在允许范围",
                    19024 => "未满足关键词要求",
                    11232 => "发送过于频繁",
                    _ => "请检查机器人配置",
                };
                return Err(NotificationError::Delivery(format!(
                    "飞书未接受通知（{code}：{reason}）"
                )));
            }
        }
        "dingtalk" => {
            let Some(code) = result.get("errcode").and_then(strict_json_i64) else {
                return Err(NotificationError::Delivery("钉钉响应格式不正确".into()));
            };
            if code != 0 {
                let reason = match code {
                    310000 => "请检查关键词、签名、时间或 IP 限制",
                    40035 => "消息格式错误",
                    400101 => "访问令牌无效",
                    400102 => "机器人已停用",
                    400105 => "消息类型不支持",
                    400106 => "机器人不存在",
                    410100 => "发送过于频繁",
                    -1 => "服务暂时不可用",
                    _ => "请检查机器人配置",
                };
                return Err(NotificationError::Delivery(format!(
                    "钉钉未接受通知（{code}：{reason}）"
                )));
            }
        }
        "telegram" => {
            if result.get("ok") != Some(&Value::Bool(true)) {
                return Err(NotificationError::Delivery(
                    "Telegram 未接受通知，请检查 chat_id 和机器人权限".into(),
                ));
            }
        }
        "discord" => {
            let has_id = result
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            if !has_id {
                return Err(NotificationError::Delivery(
                    "Discord 响应缺少消息 ID".into(),
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

fn strict_json_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// Deterministic channel destination fingerprint without exposing secrets (`channels.py::destination`).
pub fn destination(config: &Value, channel: &str) -> NotificationResult<String> {
    if let Some(webhook_id) = channel.strip_prefix("webhook:") {
        let endpoint = webhook_config(config, webhook_id)?;
        let target = destination(endpoint, "webhook")?;
        let digest = hex::encode(Sha256::digest(format!("{webhook_id}:{target}").as_bytes()));
        return Ok(format!("{channel}:{digest}"));
    }
    let canonical = match channel {
        "ntfy" => {
            let server = config
                .get("server")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_NTFY_SERVER)
                .trim_end_matches('/');
            let topic = config
                .get("topic")
                .and_then(Value::as_str)
                .unwrap_or_default();
            python_json_dumps(&json!([server, topic]))
        }
        "bark" => {
            let server = config
                .get("barkServer")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_BARK_SERVER)
                .trim_end_matches('/');
            let key = config
                .get("barkKey")
                .and_then(Value::as_str)
                .unwrap_or_default();
            python_json_dumps(&json!([server, key]))
        }
        "pushplus" => {
            let token = config
                .get("pushplusToken")
                .and_then(Value::as_str)
                .unwrap_or_default();
            python_json_dumps(&json!([token]))
        }
        "webhook" => {
            let url = config
                .get("webhookUrl")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut headers: Vec<(String, String)> = config
                .get("webhookHeaders")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                        .collect()
                })
                .unwrap_or_default();
            headers.sort();
            let headers_arr: Vec<Value> = headers.into_iter().map(|(k, v)| json!([k, v])).collect();
            let provider = config
                .get("webhookProvider")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let resolved = resolved_webhook_provider(config);
            let sign_enabled = config
                .get("webhookSignEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let sign_secret = config
                .get("webhookSignSecret")
                .and_then(Value::as_str)
                .unwrap_or_default();
            python_json_dumps(&json!([
                url,
                headers_arr,
                provider,
                resolved,
                sign_enabled,
                sign_secret
            ]))
        }
        _ => return Err(NotificationError::Validation("未知通知通道".into())),
    };
    let digest = hex::encode(Sha256::digest(canonical.as_bytes()));
    Ok(format!("{channel}:{digest}"))
}

fn python_json_dumps(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(true) => "true".into(),
        Value::Bool(false) => "false".into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => escape_python_ascii_json_str(s),
        Value::Array(items) => {
            let inner: Vec<String> = items.iter().map(python_json_dumps).collect();
            format!("[{}]", inner.join(", "))
        }
        Value::Object(map) => {
            let inner: Vec<String> = map
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}: {}",
                        escape_python_ascii_json_str(k),
                        python_json_dumps(v)
                    )
                })
                .collect();
            format!("{{{}}}", inner.join(", "))
        }
    }
}

fn escape_python_ascii_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) <= 0x7E => out.push(c),
            c if (c as u32) <= 0xFFFF => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => {
                let code = (c as u32) - 0x10000;
                let hi = 0xD800 + ((code >> 10) & 0x3FF);
                let lo = 0xDC00 + (code & 0x3FF);
                out.push_str(&format!("\\u{hi:04x}\\u{lo:04x}"));
            }
        }
    }
    out.push('"');
    out
}

/// Active notification channels and their target hashes (`channels.py::channels`).
pub fn channels(config: &Value) -> NotificationResult<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    for (name, field) in [
        ("ntfy", "enabled"),
        ("bark", "barkEnabled"),
        ("pushplus", "pushplusEnabled"),
        ("webhook", "webhookEnabled"),
    ] {
        if config.get(field).and_then(Value::as_bool).unwrap_or(false) {
            result.insert(name.into(), destination(config, name)?);
        }
    }
    if let Some(rows) = config.get("webhookEndpoints").and_then(Value::as_array) {
        for row in rows {
            if row
                .get("webhookEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                && let Some(id) = row.get("webhookId").and_then(Value::as_str)
            {
                let name = format!("webhook:{id}");
                result.insert(name.clone(), destination(config, &name)?);
            }
        }
    }
    Ok(result)
}

/// Build click jump link (`channels.py::Notifications.click_url`).
pub fn click_url(
    config: &Value,
    thread_id: &str,
    host: &str,
    origins: &[String],
    public_url: &str,
) -> String {
    let encoded_thread = percent_encode_path_component(thread_id);
    let mut sorted_origins = origins.to_vec();
    sorted_origins.sort();

    let click_base = config
        .get("clickBase")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut base = if !click_base.is_empty() {
        click_base.to_owned()
    } else if !public_url.is_empty() {
        public_url.to_owned()
    } else {
        sorted_origins
            .iter()
            .find(|o| o.starts_with("https://"))
            .cloned()
            .unwrap_or_default()
    };
    if base.is_empty() {
        base = sorted_origins
            .iter()
            .find(|o| {
                ParsedHttpUrl::parse(o)
                    .map(|p| !matches!(p.hostname.as_str(), "127.0.0.1" | "localhost"))
                    .unwrap_or(false)
            })
            .cloned()
            .unwrap_or_default();
    }
    if base.is_empty() {
        return String::new();
    }
    let trimmed_base = base.trim_end_matches('/');
    if config
        .get("mobileAppLinks")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        format!(
            "codexbridge://open?origin={}&thread={encoded_thread}&host={}",
            percent_encode_path_component(trimmed_base),
            percent_encode_path_component(host),
        )
    } else {
        format!(
            "{trimmed_base}/#{encoded_thread}~{}",
            percent_encode_path_component(host)
        )
    }
}

/// Extract opt-in final answer preview, skipping commentary/questions/tool output (`channels.py::Notifications._answer_preview`).
pub fn answer_preview(turn: &Value) -> String {
    if turn.get("status").and_then(Value::as_str) != Some("completed") {
        return String::new();
    }
    let messages = turn
        .get("items")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .or_else(|| turn.get("messages").and_then(Value::as_array));
    let Some(items) = messages else {
        return String::new();
    };
    for message in items.iter().rev() {
        let Some(obj) = message.as_object() else {
            continue;
        };
        if obj.get("phase").and_then(Value::as_str) == Some("commentary") {
            continue;
        }
        if obj
            .get("questions")
            .is_some_and(|q| !q.is_null() && q.as_array().is_none_or(|a| !a.is_empty()))
        {
            continue;
        }
        let is_agent = obj.get("type").and_then(Value::as_str) == Some("agentMessage")
            || obj.get("role").and_then(Value::as_str) == Some("assistant");
        if !is_agent {
            continue;
        }
        let text = obj
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| obj.get("content").and_then(Value::as_str));
        if let Some(raw) = text {
            let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            if !collapsed.is_empty() {
                let count = collapsed.chars().count();
                if count > 280 {
                    let prefix: String = collapsed.chars().take(280).collect();
                    return format!("{prefix}…");
                }
                return collapsed;
            }
        }
    }
    String::new()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationEventKind {
    Request,
    Completion,
    Attention,
}

impl NotificationEventKind {
    pub fn webhook_event(&self) -> &'static str {
        match self {
            Self::Request => "approval.required",
            Self::Completion => "task.completed",
            Self::Attention => "task.attention",
        }
    }
}

/// Format notification heading, body, and client label (`channels.py::Notifications._send_keys`).
pub fn format_task_notification(
    config: &Value,
    host: &str,
    title: &str,
    channel: &str,
    kind: NotificationEventKind,
    pending_count: usize,
    answer_preview_text: Option<&str>,
) -> (String, String, &'static str) {
    let provider = desktop_provider(host);
    let client = match provider {
        Some("claude") => "Claude",
        Some("deepseek") => "DSH",
        Some("zcode") => "ZCode",
        Some("antigravity") => "Antigravity",
        _ => "Codex",
    };
    let suffix = match kind {
        NotificationEventKind::Attention => " 需要你处理",
        NotificationEventKind::Completion => " 运行已完成",
        NotificationEventKind::Request => " 需要你的确认",
    };
    let heading = format!("{client}{suffix}");

    let include_title = config
        .get("includeTitle")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let include_answer = config
        .get("includeAnswer")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let truncated_title: String = title.chars().take(120).collect();

    let mut body = match kind {
        NotificationEventKind::Attention => {
            "本轮运行遇到问题，请打开聊天查看并手动继续或调整模型。".into()
        }
        NotificationEventKind::Completion => {
            format!("有 {pending_count} 次运行已完成，请打开聊天查看。")
        }
        NotificationEventKind::Request => {
            format!("有 {pending_count} 项请求等待处理，请打开聊天查看。")
        }
    };

    if include_title {
        body = if channel == "mobile" {
            truncated_title.clone()
        } else {
            format!("{truncated_title}\n{body}")
        };
    }

    if kind == NotificationEventKind::Completion
        && include_answer
        && let Some(preview) = answer_preview_text
        && !preview.is_empty()
    {
        body = if include_title {
            format!("{truncated_title}\n{preview}")
        } else {
            preview.to_owned()
        };
    }

    (heading, body, client)
}

/// Enabled fixed entries, live tunnels, and selected LAN listeners in click order (`addresses.py::entry_urls`).
pub fn entry_urls(
    preferences: &Value,
    hosts: &[String],
    quick_url: &str,
    external_status: Option<&Value>,
    lan_addresses: Option<&[String]>,
) -> Vec<String> {
    let mut urls = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_unique = |candidate: String| {
        if seen.insert(candidate.clone()) {
            urls.push(candidate);
        }
    };

    if let Some(connections) = preferences.get("connections").and_then(Value::as_array) {
        for entry in connections {
            if entry.get("enabled").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let mode = entry
                .get("accessMode")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let connected = matches!(mode, "nas" | "external")
                || (matches!(mode, "server" | "cloudflare" | "tailscale")
                    && entry
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(|id| external_status.and_then(|s| s.get(id)))
                        .and_then(|s| s.get("state"))
                        .and_then(Value::as_str)
                        == Some("connected"));
            if connected && let Some(public_url) = entry.get("publicUrl").and_then(Value::as_str) {
                push_unique(public_url.trim_end_matches('/').to_owned());
            }
        }
    }

    if !quick_url.is_empty() {
        push_unique(quick_url.trim_end_matches('/').to_owned());
    }

    if preferences
        .get("lan")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let port = preferences
            .get("port")
            .and_then(Value::as_u64)
            .unwrap_or(8787);
        let (selected_filter, ordered_hosts): (Option<BTreeSet<&str>>, Vec<String>) =
            if let Some(live) = lan_addresses {
                let mut parsed_ips: Vec<(IpAddr, String)> = live
                    .iter()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter_map(|h| h.parse::<IpAddr>().ok().map(|ip| (ip, h.clone())))
                    .collect();
                parsed_ips.sort_by(|(a, _), (b, _)| cmp_ip_addr(a, b));
                (None, parsed_ips.into_iter().map(|(_, s)| s).collect())
            } else {
                let selected: BTreeSet<&str> = preferences
                    .get("lanAddresses")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                (Some(selected), hosts.to_vec())
            };

        for host in ordered_hosts {
            let Ok(ip) = host.parse::<IpAddr>() else {
                continue;
            };
            if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
                continue;
            }
            if selected_filter
                .as_ref()
                .is_none_or(|set| set.contains(host.as_str()))
            {
                push_unique(format!("http://{host}:{port}"));
            }
        }
    }

    urls
}

fn cmp_ip_addr(left: &IpAddr, right: &IpAddr) -> std::cmp::Ordering {
    match (left, right) {
        (IpAddr::V4(a), IpAddr::V4(b)) => a.octets().cmp(&b.octets()),
        (IpAddr::V6(a), IpAddr::V6(b)) => a.octets().cmp(&b.octets()),
        (IpAddr::V4(_), IpAddr::V6(_)) => std::cmp::Ordering::Less,
        (IpAddr::V6(_), IpAddr::V4(_)) => std::cmp::Ordering::Greater,
    }
}

/// Format gateway address notification message (`addresses.py::address_message`).
pub fn address_message(
    config: &Value,
    urls: &[String],
    first: bool,
    test: bool,
) -> (String, String) {
    let suffix = if test {
        "入口通知测试"
    } else if first {
        "网关已启动"
    } else {
        "访问入口已更新"
    };
    let title = format!("Codex Mobile Bridge · {suffix}");
    let name = config
        .get("addressName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Codex Mobile Bridge");
    let intro = if first {
        format!("{name}已启动。")
    } else {
        format!("{name}的当前访问入口如下。")
    };
    let body = format!(
        "{intro}\n访问地址：\n{}\n局域网地址需在同一网络访问；固定域名需要先完成部署。\n请使用原网关登录方式访问。",
        urls.join("\n")
    );
    (title, body)
}

/// Update `notification-status.json` with fault tolerance for corrupt status files (`channels.py::Notifications._write_status`).
pub fn write_notification_status(
    data_dir: &Path,
    channel: Option<&str>,
    updates: &Map<String, Value>,
) -> NotificationResult<()> {
    let path = data_dir.join("notification-status.json");
    let prior = read_status_json(&path);
    let mut current = prior.clone();

    if let Some(ch) = channel {
        let mut record = current
            .get(ch)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(new_target) = updates.get("target")
            && record.get("target") != Some(new_target)
        {
            record.clear();
        }
        for (k, v) in updates {
            record.insert(k.clone(), v.clone());
        }
        current.insert(ch.to_owned(), Value::Object(record));
    } else {
        for (k, v) in updates {
            current.insert(k.clone(), v.clone());
        }
    }

    if current != prior {
        write_json(&path, &Value::Object(current))?;
    }
    Ok(())
}

/// Exponential retry backoff bounded at 300 seconds: `min(300, 5 * 2^min(attempts, 6))`.
pub fn retry_backoff_seconds(attempts: u32) -> u64 {
    let shift = attempts.min(6);
    (5_u64.saturating_mul(1_u64 << shift)).min(300)
}

/// Validate `address-notifications.json` schema (`addresses.py::_valid_state`).
pub fn valid_address_notification_state(state: &Value) -> bool {
    let Some(obj) = state.as_object() else {
        return false;
    };
    for field in ["instanceId", "eventId"] {
        if let Some(v) = obj.get(field)
            && !v.is_string()
        {
            return false;
        }
    }
    if let Some(urls) = obj.get("urls") {
        let Some(arr) = urls.as_array() else {
            return false;
        };
        if !arr.iter().all(Value::is_string)
            || !obj.get("first").is_some_and(Value::is_boolean)
            || !obj.contains_key("deliveries")
        {
            return false;
        }
    }
    if let Some(deliveries) = obj.get("deliveries") {
        let Some(records) = deliveries.as_object() else {
            return false;
        };
        for record_val in records.values() {
            let Some(record) = record_val.as_object() else {
                return false;
            };
            if let Some(d) = record.get("delivered")
                && !d.is_boolean()
            {
                return false;
            }
            if let Some(a) = record.get("attempts")
                && a.as_i64().is_none_or(|n| n < 0)
            {
                return false;
            }
            for field in ["next", "time"] {
                if let Some(ts) = record.get(field) {
                    let valid_num = ts.as_f64().is_some_and(f64::is_finite);
                    if !valid_num {
                        return false;
                    }
                }
            }
        }
    }
    true
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadedAddressState {
    pub state: Value,
    pub unavailable: bool,
    pub preserved_evidence: Option<PathBuf>,
}

/// Load `address-notifications.json`, preserving corrupt snapshots without moving concurrent writes (`addresses.py::AddressNotifications._load_state`).
pub fn load_address_notification_state(data_dir: &Path, instance_id: &str) -> LoadedAddressState {
    let path = data_dir.join("address-notifications.json");
    let raw = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return LoadedAddressState {
                state: json!({}),
                unavailable: false,
                preserved_evidence: None,
            };
        }
        Err(_) => {
            return LoadedAddressState {
                state: json!({}),
                unavailable: true,
                preserved_evidence: None,
            };
        }
    };

    if let Ok(text) = std::str::from_utf8(&raw)
        && let Ok(parsed) = serde_json::from_str::<Value>(text)
        && valid_address_notification_state(&parsed)
    {
        let matches_instance =
            parsed.get("instanceId").and_then(Value::as_str) == Some(instance_id);
        return LoadedAddressState {
            state: if matches_instance { parsed } else { json!({}) },
            unavailable: false,
            preserved_evidence: None,
        };
    }

    let created = tempfile::Builder::new()
        .prefix("address-notifications.json.corrupt-")
        .tempfile_in(data_dir);
    let mut temp = match created {
        Ok(file) => file,
        Err(_) => {
            return LoadedAddressState {
                state: json!({}),
                unavailable: true,
                preserved_evidence: None,
            };
        }
    };
    if temp.write_all(&raw).is_err() || temp.as_file().sync_all().is_err() {
        return LoadedAddressState {
            state: json!({}),
            unavailable: true,
            preserved_evidence: None,
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o600));
    }
    match temp.keep() {
        Ok((_, evidence_path)) => LoadedAddressState {
            state: json!({}),
            unavailable: false,
            preserved_evidence: Some(evidence_path),
        },
        Err(_) => LoadedAddressState {
            state: json!({}),
            unavailable: true,
            preserved_evidence: None,
        },
    }
}

/// Format generic FCM / APNs / Live Activity native push payload (`push.py::payload`).
pub fn format_push_payload(device: &Value, event: &Value, now_secs: i64) -> Value {
    let host = event.get("host").and_then(Value::as_str).unwrap_or("local");
    let provider = desktop_provider(host).unwrap_or("codex");
    let thread_id = event
        .get("threadId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let sequence = event
        .get("sequence")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .to_string();
    let stream_id = event
        .get("streamId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let origin = device
        .get("origin")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let token = device
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let device_kind = device.get("kind").and_then(Value::as_str).unwrap_or("apns");
    let event_kind = event
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("request");

    let title = match event_kind {
        "attention" => "运行遇到问题，需要你处理",
        "completion" => "本轮已结束",
        _ => "有任务等待你确认",
    };
    let client = match provider {
        "claude" => "Claude",
        "deepseek" => "DeepSeek Harness",
        "zcode" => "ZCode",
        "antigravity" => "Antigravity",
        _ => "Codex",
    };
    let heading = format!("{client} · Codex Bridge");

    if device_kind == "fcm" {
        if device.get("sourceIcon") == Some(&Value::Bool(true)) {
            return json!({
                "message": {
                    "token": token,
                    "data": {
                        "origin": origin,
                        "thread": thread_id,
                        "host": host,
                        "provider": provider,
                        "sequence": sequence,
                        "streamId": stream_id,
                        "title": heading,
                        "body": title,
                    },
                    "android": {
                        "priority": "high",
                        "ttl": "3600s",
                    }
                }
            });
        }
        return json!({
            "message": {
                "token": token,
                "notification": {
                    "title": heading,
                    "body": title,
                },
                "data": {
                    "origin": origin,
                    "thread": thread_id,
                    "host": host,
                    "provider": provider,
                    "sequence": sequence,
                    "streamId": stream_id,
                },
                "android": {
                    "priority": "high",
                    "ttl": "3600s",
                    "notification": {
                        "channel_id": "tasks",
                        "tag": format!("bridge|{origin}|{sequence}"),
                    }
                }
            }
        });
    }

    if device_kind == "activity" {
        let phase =
            event
                .get("phase")
                .and_then(Value::as_str)
                .unwrap_or(if event_kind == "completion" {
                    "ended"
                } else {
                    "waiting"
                });
        let mut aps = json!({
            "timestamp": now_secs,
            "event": if event_kind == "completion" { "end" } else { "update" },
            "content-state": {
                "phase": phase,
                "updatedAt": now_secs - 978_307_200,
            }
        });
        if event_kind == "completion" {
            aps["dismissal-date"] = json!(now_secs + 300);
        } else {
            aps["stale-date"] = json!(now_secs + 300);
        }
        return json!({ "aps": aps });
    }

    json!({
        "aps": {
            "alert": {
                "title": heading,
                "body": title,
            },
            "sound": "default",
            "thread-id": thread_id,
            "mutable-content": 1,
        },
        "origin": origin,
        "thread": thread_id,
        "host": host,
        "provider": provider,
        "sequence": sequence,
        "streamId": stream_id,
    })
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CompletionRecord {
    pub anchor: Option<String>,
    pub running: Vec<String>,
    pub pending: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<i64>,
    #[serde(default)]
    pub title: String,
}

/// Delivery key derivation (`channels.py::Notifications._delivery_key`).
pub fn delivery_key(
    host: &str,
    thread_id: &str,
    event_id: &str,
    kind: Option<&str>,
    target: &str,
) -> String {
    let identity = match kind {
        Some(tag) => python_json_dumps(&json!([host, thread_id, event_id, tag])),
        None => python_json_dumps(&json!([host, thread_id, event_id])),
    };
    let hash = hex::encode(Sha256::digest(identity.as_bytes()));
    if target.is_empty() {
        hash
    } else {
        format!("{target}:{hash}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_config_validation_masking_and_secret_preservation() -> NotificationResult<()> {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();

        assert_eq!(settings(dir)?["webhookEnabled"], false);
        let first_url = "https://receiver.example/private/key?signature=signed";
        save_settings(
            dir,
            &json!({
                "webhookEnabled": true,
                "webhookUrl": first_url,
                "webhookHeaders": { "Authorization": "Bearer private" },
            }),
        )?;

        let visible = visible_webhook(&settings(dir)?);
        assert_eq!(visible["webhookUrlDisplay"], "https://receiver.example");
        assert_eq!(visible["webhookUrl"], "");
        assert_eq!(visible["webhookHeaders"], json!({}));
        assert_eq!(visible["hasWebhookUrl"], true);
        assert_eq!(visible["hasWebhookHeaders"], true);
        assert!(!visible.to_string().contains("private"));

        // Blank fields preserve URL and headers when URL doesn't change
        save_settings(dir, &json!({ "webhookUrl": "", "webhookHeaders": {} }))?;
        assert_eq!(settings(dir)?["webhookUrl"], first_url);
        assert_eq!(
            settings(dir)?["webhookHeaders"],
            json!({ "Authorization": "Bearer private" })
        );

        // Changing URL clears saved headers
        save_settings(
            dir,
            &json!({ "webhookUrl": "https://other.example/path?key=second" }),
        )?;
        assert_eq!(settings(dir)?["webhookHeaders"], json!({}));

        save_settings(
            dir,
            &json!({ "webhookEnabled": false, "clearWebhookUrl": true }),
        )?;
        assert_eq!(settings(dir)?["webhookUrl"], "");

        for invalid_url in [
            "http://remote.example/hook",
            "https://u:p@example.com",
            "https://example.com/#frag",
            "ftp://example.com",
            "https://example.com/\rInjected",
            "https://[broken",
        ] {
            assert!(
                save_settings(dir, &json!({ "webhookUrl": invalid_url })).is_err(),
                "{invalid_url}"
            );
        }

        for invalid_headers in [
            json!({ "Host": "bad" }),
            json!({ "Content-Length": "3" }),
            json!({ "Sec-Fetch-Mode": "cors" }),
            json!({ "Proxy-Auth": "secret" }),
            json!({ "X-Test": "one\r\ntwo" }),
            json!({ "Bad Header": "x" }),
        ] {
            assert!(save_settings(dir, &json!({ "webhookHeaders": invalid_headers })).is_err());
        }

        let deep_array = format!("{}0{}", "[".repeat(40), "]".repeat(40));
        for invalid_tpl in [
            "{\"{{event}}\": 1}",
            "{\"x\": \"{{unknown}}\"}",
            "{\"x\": \"{{event\"}",
            "{bad",
            "{\"x\": NaN}",
            "{\"x\": \"\\ud800\"}",
            deep_array.as_str(),
        ] {
            assert!(
                save_settings(dir, &json!({ "webhookBodyTemplate": invalid_tpl })).is_err(),
                "{invalid_tpl}"
            );
        }
        Ok(())
    }

    #[test]
    fn ntfy_bark_and_pushplus_validation_preservation_and_requests() -> NotificationResult<()> {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();

        // PushPlus validation & preservation
        assert!(save_settings(dir, &json!({ "pushplusEnabled": true })).is_err());
        save_settings(
            dir,
            &json!({ "pushplusEnabled": true, "pushplusToken": "private-token" }),
        )?;
        assert_eq!(
            save_settings(dir, &json!({ "pushplusToken": "" }))?["pushplusToken"],
            "private-token"
        );
        for bad in [json!(123), json!("x\ny"), json!("x y")] {
            assert!(save_settings(dir, &json!({ "pushplusToken": bad })).is_err());
        }
        assert!(save_settings(dir, &json!({ "clearPushplusToken": true })).is_err());
        assert_eq!(
            save_settings(
                dir,
                &json!({ "pushplusEnabled": false, "clearPushplusToken": true })
            )?["pushplusToken"],
            ""
        );

        // Bark validation, server change clears key, and HTTP response sanitization
        save_settings(
            dir,
            &json!({ "barkEnabled": true, "barkKey": "private-key" }),
        )?;
        save_settings(dir, &json!({ "barkKey": "" }))?;
        assert_eq!(settings(dir)?["barkKey"], "private-key");
        for bad in [
            json!({ "barkEnabled": "yes" }),
            json!({ "barkKey": "https://api.day.app/key" }),
            json!({ "barkKey": "a\nb" }),
            json!({ "barkKey": 1 }),
            json!({ "barkServer": "https://user:pass@example.com" }),
            json!({ "barkServer": "https://new.example.com", "barkKey": "" }),
        ] {
            assert!(save_settings(dir, &bad).is_err());
            assert_eq!(settings(dir)?["barkKey"], "private-key");
        }
        save_settings(
            dir,
            &json!({
                "barkEnabled": false,
                "barkServer": "https://new.example.com",
                "barkKey": ""
            }),
        )?;
        assert_eq!(settings(dir)?["barkKey"], "");

        let bark_req = build_bark_request(
            &json!({ "barkServer": "http://127.0.0.1:8080/bark/", "barkKey": "private-key" }),
            "待确认",
            "请查看聊天",
            "https://example.com/#thread~remote",
        )?;
        assert_eq!(bark_req.url, "http://127.0.0.1:8080/bark/push");
        assert!(bark_req.bypass_system_proxy);
        let bark_json: Value = serde_json::from_slice(&bark_req.body).unwrap();
        assert_eq!(
            bark_json,
            json!({
                "device_key": "private-key",
                "title": "待确认",
                "body": "请查看聊天",
                "group": "Codex Mobile Bridge",
                "url": "https://example.com/#thread~remote",
            })
        );
        assert!(validate_bark_response(200, br#"{"code":200}"#).is_ok());
        for (code, raw) in [
            (200, &br#"{"code":400,"message":"private-key"}"#[..]),
            (200, b"not json"),
            (200, b"[]"),
            (200, b"{}"),
            (400, b"private-key"),
            (302, b""),
        ] {
            let err = validate_bark_response(code, raw).unwrap_err();
            assert!(!err.to_string().contains("private-key"));
        }

        // ntfy token preservation & Bearer header
        save_settings(
            dir,
            &json!({ "enabled": true, "topic": "test", "token": "secret-token" }),
        )?;
        save_settings(dir, &json!({ "token": "" }))?;
        assert_eq!(settings(dir)?["token"], "secret-token");
        let ntfy_req = build_ntfy_request(
            &settings(dir)?,
            "待确认",
            "Open chat",
            "https://example.com/#thread",
        )?;
        assert_eq!(
            ntfy_req.headers.get("Authorization").map(String::as_str),
            Some("Bearer secret-token")
        );
        let ntfy_body: Value = serde_json::from_slice(&ntfy_req.body).unwrap();
        assert_eq!(ntfy_body["click"], "https://example.com/#thread");
        assert!(ntfy_body.get("token").is_none());

        save_settings(
            dir,
            &json!({ "server": "https://new.example.com", "token": "" }),
        )?;
        assert_eq!(settings(dir)?["token"], "");
        Ok(())
    }

    #[test]
    fn channel_test_uses_current_time_and_rejects_unrelated_or_invalid_endpoint_ids()
    -> NotificationResult<()> {
        let config = json!({
            "webhookUrl":"https://open.feishu.cn/open-apis/bot/v2/hook/test",
            "webhookSignEnabled":true, "webhookSignSecret":"fixture", "topic":"test"
        });
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let before = now();
        let request = build_test_request(&config, "webhook", None)?;
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let timestamp = body["timestamp"].as_str().unwrap().parse::<u64>().unwrap();
        assert!((before..=now()).contains(&timestamp));
        assert!(build_test_request(&config, "webhook", Some(&Value::Null)).is_err());
        assert!(build_test_request(&config, "webhook", Some(&json!("missing"))).is_err());
        assert!(build_test_request(&config, "ntfy", Some(&json!("legacy"))).is_err());
        assert!(validate_delivery_response("ntfy", 204, b"").is_ok());
        assert!(validate_delivery_response("ntfy", 302, b"{}").is_err());
        assert!(validate_delivery_response("feishu", 200, b"").is_err());
        Ok(())
    }

    #[test]
    fn feishu_and_dingtalk_signing_presets_and_safe_response_errors() -> NotificationResult<()> {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();

        // Provider resolution & round-trip preset preservation
        for bad_feishu in [
            "https://open.feishu.cn.evil.example/open-apis/bot/v2/hook/x",
            "https://open.feishu.cn/other/bot/v2/hook/x",
            "https://oapi.dingtalk.com.evil/robot/send",
            "https://api.telegram.org/botprivate/getMe",
        ] {
            assert_eq!(
                resolved_webhook_provider(&json!({ "webhookUrl": bad_feishu })),
                "generic"
            );
        }

        let feishu_url = "https://open.feishu.cn/open-apis/bot/v2/hook/private";
        let cfg = save_settings(dir, &json!({ "webhookUrl": feishu_url }))?;
        let eff = visible_webhook(&cfg)["webhookBodyTemplate"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(eff, FEISHU_WEBHOOK_TEMPLATE);
        let saved = save_settings(dir, &json!({ "webhookBodyTemplate": eff }))?;
        assert_eq!(saved["webhookBodyTemplate"], DEFAULT_WEBHOOK_TEMPLATE);
        let switched = save_settings(
            dir,
            &json!({
                "webhookUrl": "https://receiver.example/hook",
                "webhookBodyTemplate": eff
            }),
        )?;
        assert!(
            visible_webhook(&switched)["webhookBodyTemplate"]
                .as_str()
                .unwrap()
                .contains("\"event\"")
        );

        // Feishu HMAC-SHA256 signing
        let signed_feishu = save_settings(
            dir,
            &json!({
                "webhookUrl": feishu_url,
                "webhookSignEnabled": true,
                "webhookSignSecret": "private-secret"
            }),
        )?;
        let req1 = build_webhook_request(
            &signed_feishu,
            &WebhookContext {
                title: "标题",
                body: "内容",
                click: "https://example.com",
                now_millis: 1_700_000_000_000,
                ..WebhookContext::default()
            },
        )?;
        let body1: Value = serde_json::from_slice(&req1.body).unwrap();
        let expected_feishu_sign = BASE64.encode(hmac_sha256(b"1700000000\nprivate-secret", b""));
        assert_eq!(body1["timestamp"], "1700000000");
        assert_eq!(body1["sign"], expected_feishu_sign);
        assert_eq!(body1["content"]["text"], "标题\n内容\nhttps://example.com");

        let req2 = build_webhook_request(
            &signed_feishu,
            &WebhookContext {
                title: "标题",
                body: "内容",
                now_millis: 1_700_000_001_000,
                ..WebhookContext::default()
            },
        )?;
        let body2: Value = serde_json::from_slice(&req2.body).unwrap();
        assert_ne!(body1["sign"], body2["sign"]);

        assert!(
            save_settings(
                dir,
                &json!({ "webhookBodyTemplate": "{\"timestamp\":\"x\",\"msg_type\":\"text\"}" })
            )
            .is_err()
        );
        assert!(save_settings(dir, &json!({ "webhookBodyTemplate": "[]" })).is_err());

        assert!(validate_webhook_response("feishu", 200, br#"{"code":0}"#).is_ok());
        assert!(validate_webhook_response("feishu", 200, br#"{"StatusCode":0}"#).is_ok());
        for code in [9499, 19002, 19021, 19022, 19024, 11232, 99999] {
            let raw = json!({ "code": code, "msg": "private-secret" }).to_string();
            let err = validate_webhook_response("feishu", 200, raw.as_bytes()).unwrap_err();
            assert!(err.to_string().contains(&code.to_string()));
            assert!(!err.to_string().contains("private-secret"));
        }

        // DingTalk HMAC-SHA256 signing in query string
        let signed_dingtalk = save_settings(
            dir,
            &json!({
                "webhookUrl": "https://oapi.dingtalk.com/robot/send?access_token=private&timestamp=old&sign=old",
                "webhookProvider": "dingtalk",
                "webhookSignEnabled": true,
                "webhookSignSecret": "dingtalk-secret"
            }),
        )?;
        let dt_req = build_webhook_request(
            &signed_dingtalk,
            &WebhookContext {
                title: "title",
                body: "body",
                now_millis: 1_700_000_000_123,
                ..WebhookContext::default()
            },
        )?;
        let parsed_dt = ParsedHttpUrl::parse(&dt_req.url).unwrap();
        let pairs: BTreeMap<String, String> =
            parse_query_pairs(&parsed_dt.query).into_iter().collect();
        let expected_dt_sign = BASE64.encode(hmac_sha256(
            b"dingtalk-secret",
            b"1700000000123\ndingtalk-secret",
        ));
        assert_eq!(
            pairs.get("access_token").map(String::as_str),
            Some("private")
        );
        assert_eq!(
            pairs.get("timestamp").map(String::as_str),
            Some("1700000000123")
        );
        assert_eq!(
            pairs.get("sign").map(String::as_str),
            Some(expected_dt_sign.as_str())
        );

        let dt_err = validate_webhook_response(
            "dingtalk",
            200,
            br#"{"errcode":310000,"errmsg":"private token"}"#,
        )
        .unwrap_err();
        assert!(dt_err.to_string().contains("310000"));
        assert!(!dt_err.to_string().contains("private token"));
        Ok(())
    }

    #[test]
    fn discord_telegram_template_escaping_and_multiple_named_webhooks() -> NotificationResult<()> {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();

        // Template JSON escaping prevents quote/newline injection
        let custom = save_settings(
            dir,
            &json!({
                "webhookSignEnabled": false,
                "webhookEnabled": true,
                "webhookUrl": "http://127.0.0.1:9999/receiver?signature=abc",
                "webhookBodyTemplate": "{\"event\":\"{{event}}\",\"event_id\":\"{{event_id}}\",\"nested\":[\"{{body}}\",\"{{session_name}}\"],\"count\":\"{{count}}\"}"
            }),
        )?;
        let rendered = build_webhook_request(
            &custom,
            &WebhookContext {
                title: "标题",
                body: "中文 \"引号\"\n换行",
                event: "task.completed",
                session_name: "私密聊天",
                count: 2,
                ..WebhookContext::default()
            },
        )?;
        let rendered_doc: Value = serde_json::from_slice(&rendered.body).unwrap();
        assert_eq!(rendered_doc["event"], "task.completed");
        assert_eq!(
            rendered_doc["nested"],
            json!(["中文 \"引号\"\n换行", "私密聊天"])
        );
        assert_eq!(rendered_doc["count"], "2");
        assert!(!rendered_doc["event_id"].as_str().unwrap().is_empty());

        // Discord wait=true & limits
        let discord = save_settings(
            dir,
            &json!({
                "webhookUrl": "https://discord.com/api/webhooks/123/private?thread_id=456&wait=false",
                "webhookProvider": "discord",
                "webhookBodyTemplate": DEFAULT_WEBHOOK_TEMPLATE
            }),
        )?;
        let discord_req = build_webhook_request(
            &discord,
            &WebhookContext {
                title: "title",
                body: "body",
                ..WebhookContext::default()
            },
        )?;
        let discord_query: BTreeMap<String, String> =
            parse_query_pairs(&ParsedHttpUrl::parse(&discord_req.url).unwrap().query)
                .into_iter()
                .collect();
        assert_eq!(
            discord_query.get("thread_id").map(String::as_str),
            Some("456")
        );
        assert_eq!(discord_query.get("wait").map(String::as_str), Some("true"));
        assert!(validate_webhook_response("discord", 204, b"").is_err());
        assert!(validate_webhook_response("discord", 200, br#"{"id":"789"}"#).is_ok());

        let long_body = "x".repeat(2001);
        assert!(
            build_webhook_request(
                &discord,
                &WebhookContext {
                    body: &long_body,
                    ..WebhookContext::default()
                }
            )
            .is_err()
        );

        // Telegram chat_id & 4096 char limit
        let tg_default = save_settings(
            dir,
            &json!({
                "webhookUrl": "https://api.telegram.org/botprivate/sendMessage",
                "webhookProvider": "telegram",
                "webhookBodyTemplate": DEFAULT_WEBHOOK_TEMPLATE
            }),
        )?;
        assert!(
            build_webhook_request(&tg_default, &WebhookContext::default())
                .unwrap_err()
                .to_string()
                .contains("chat_id")
        );
        let tg_valid = save_settings(
            dir,
            &json!({ "webhookBodyTemplate": "{\"chat_id\":\"123\",\"text\":\"{{body}}\"}" }),
        )?;
        assert!(
            build_webhook_request(
                &tg_valid,
                &WebhookContext {
                    body: "hello",
                    ..WebhookContext::default()
                }
            )
            .is_ok()
        );
        let tg_err = validate_webhook_response(
            "telegram",
            200,
            br#"{"ok":false,"description":"private token"}"#,
        )
        .unwrap_err();
        assert!(!tg_err.to_string().contains("private token"));

        // Named webhook endpoints preserve legacy target, mask secrets, and delete cleanly
        save_settings(
            dir,
            &json!({
                "webhookEnabled": true,
                "webhookProvider": "auto",
                "webhookUrl": "https://receiver.example/legacy-private",
                "webhookBodyTemplate": DEFAULT_WEBHOOK_TEMPLATE
            }),
        )?;
        let legacy_target = channels(&settings(dir)?)?["webhook"].clone();
        let (_, first_id) = save_webhook_endpoint(
            dir,
            &json!({
                "action": "upsert",
                "webhookName": "飞书甲",
                "webhookEnabled": true,
                "webhookUrl": "https://open.feishu.cn/open-apis/bot/v2/hook/one",
                "webhookSignEnabled": true,
                "webhookSignSecret": "private-sign"
            }),
        )?;
        let (both_cfg, second_id) = save_webhook_endpoint(
            dir,
            &json!({
                "action": "upsert",
                "webhookName": "飞书乙",
                "webhookEnabled": true,
                "webhookUrl": "https://open.feishu.cn/open-apis/bot/v2/hook/one"
            }),
        )?;
        let all_channels = channels(&both_cfg)?;
        assert_eq!(all_channels["webhook"], legacy_target);
        assert_eq!(all_channels.len(), 3);
        assert_ne!(
            all_channels[&format!("webhook:{first_id}")],
            all_channels[&format!("webhook:{second_id}")]
        );
        let masked = visible_webhook(&both_cfg).to_string();
        assert!(!masked.contains("private-sign"));
        assert!(!masked.contains("legacy-private"));

        let (after_del, selected) =
            save_webhook_endpoint(dir, &json!({ "action": "delete", "webhookId": "legacy" }))?;
        assert_eq!(selected, first_id);
        assert!(!channels(&after_del)?.contains_key("webhook"));
        Ok(())
    }

    #[test]
    fn corrupt_status_tolerance_address_corrupt_evidence_and_formatting() -> NotificationResult<()>
    {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let status_path = dir.join("notification-status.json");

        for raw in ["{corrupt", "[]"] {
            fs::write(&status_path, raw).unwrap();
            assert!(read_status_json(&status_path).is_empty());
            let mut updates = Map::new();
            updates.insert("error".into(), json!("扫描异常"));
            write_notification_status(dir, None, &updates)?;
            assert_eq!(read_json(&status_path, json!({}))?["error"], "扫描异常");
        }
        fs::write(&status_path, "{corrupt").unwrap();
        assert!(read_json(&status_path, json!({})).is_err());

        // Corrupt address-notifications.json preserves raw evidence snapshot
        let addr_path = dir.join("address-notifications.json");
        let corrupt_bytes = b"{\"secret\":\"not-for-logs\",";
        fs::write(&addr_path, corrupt_bytes).unwrap();
        let loaded = load_address_notification_state(dir, "instance-1");
        assert!(!loaded.unavailable);
        assert_eq!(loaded.state, json!({}));
        let evidence = loaded.preserved_evidence.unwrap();
        assert_eq!(fs::read(&evidence).unwrap(), corrupt_bytes);

        // Answer preview & click URL & entry URLs
        let turn = json!({
            "status": "completed",
            "items": [
                { "type": "agentMessage", "phase": "commentary", "text": "private reasoning" },
                { "type": "agentMessage", "phase": "final_answer", "text": "Final answer ".repeat(40) },
                { "type": "commandExecution", "text": "private command output" },
            ]
        });
        let preview = answer_preview(&turn);
        assert!(preview.starts_with("Final answer"));
        assert!(preview.chars().count() <= 281);
        assert!(!preview.contains("private"));

        let cfg = json!({ "includeTitle": false, "includeAnswer": true, "mobileAppLinks": false });
        let (heading, body, client) = format_task_notification(
            &cfg,
            "desktop:claude",
            "Private project",
            "ntfy",
            NotificationEventKind::Completion,
            1,
            Some("Final summary"),
        );
        assert_eq!(client, "Claude");
        assert_eq!(heading, "Claude 运行已完成");
        assert_eq!(body, "Final summary");
        assert!(!body.contains("Private project"));

        let jump = click_url(
            &cfg,
            "thread~1",
            "remote",
            &["http://10.0.0.1:8787".into(), "https://example.com".into()],
            "",
        );
        assert_eq!(jump, "https://example.com/#thread%7E1~remote");

        let prefs = json!({
            "port": 8787,
            "lan": true,
            "lanAddresses": ["192.168.1.3"],
            "connections": [
                { "id": "server", "accessMode": "server", "enabled": true, "publicUrl": "https://server.example/" },
                { "id": "nas", "accessMode": "nas", "enabled": true, "publicUrl": "https://nas.example/" },
                { "id": "off", "accessMode": "nas", "enabled": false, "publicUrl": "https://off.example" },
            ]
        });
        let hosts = vec![
            "127.0.0.1".into(),
            "localhost".into(),
            "::1".into(),
            "0.0.0.0".into(),
            "192.168.1.3".into(),
            "192.168.55.1".into(),
        ];
        assert_eq!(
            entry_urls(&prefs, &hosts, "", None, None),
            vec!["https://nas.example", "http://192.168.1.3:8787"]
        );
        assert_eq!(
            entry_urls(
                &prefs,
                &hosts,
                "https://quick.trycloudflare.com/",
                Some(&json!({ "server": { "state": "connected" } })),
                Some(&["192.168.0.174".into()]),
            ),
            vec![
                "https://server.example",
                "https://nas.example",
                "https://quick.trycloudflare.com",
                "http://192.168.0.174:8787",
            ]
        );
        Ok(())
    }
}
