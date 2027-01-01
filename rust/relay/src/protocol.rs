//! Shared relay boundary. No caller-selected HTTP destinations or raw IPC.

use crate::stream::{RelayError, RelayResult};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const MAX_BODY: usize = 20 * 1024 * 1024;
pub const MAX_FRAME: usize = MAX_BODY.div_ceil(3) * 4 + 16384;
pub const SESSION_SYNC_HEADER: &str = "X-Bridge-Session-Sync";
pub const UPDATES_PATH: &str = "/api/updates";
pub const CLOUD_UPDATES_PATH: &str = "/api/cloud/events";

const READ_ACTIONS: &[&str] = &[
    "",
    "catalog",
    "poll",
    "timeline",
    "detail",
    "changes",
    "sync",
    "notifications",
    "delivery",
    "side-chat",
    "terminal",
    "subagents",
    "workspace",
    "workspace/preview",
    "workspace/download",
    "workspace/info",
    "workspace/git-status",
    "workspace/git-diff",
    "workspace/git-history",
    "workspace/git-commit",
    "workspace/git-history-diff",
    "workspace/git-branches",
];

const WRITE_ACTIONS: &[&str] = &[
    "send",
    "delivery",
    "stop",
    "history",
    "respond",
    "reconnect",
    "queue",
    "settings",
    "permissions",
    "uploads",
    "message-action",
    "rename",
    "pin",
    "archive",
    "notifications",
    "goal/cancel",
    "goal/edit",
    "goal/status",
    "side-chat",
    "terminal",
    "workspace/upload",
    "workspace/git-action",
];

const DESKTOP_READ_BASE: &[&str] = &[
    "delivery",
    "list",
    "detail",
    "catalog",
    "projects",
    "account",
    "access",
    "terminal",
    "notifications",
];

const DESKTOP_WRITE_ACTIONS: &[&str] = &[
    "delivery",
    "pin",
    "send",
    "stop",
    "settings",
    "respond",
    "create",
    "access",
    "uploads",
    "terminal",
    "notifications",
    "workspace/upload",
    "workspace/git-action",
    "archive",
];

const ANTIGRAVITY_GET_ACTIONS: &[&str] = &["create-models", "tasks", "organization"];
const ANTIGRAVITY_POST_ACTIONS: &[&str] = &[
    "resume",
    "compact",
    "goal",
    "queue-action",
    "revert",
    "fork",
    "rename",
    "stop-task",
    "organization",
    "projects/browse",
    "projects/register",
    "projects/trust",
];

pub fn is_hex_lower(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub fn is_relay_uuid_36(value: &str) -> bool {
    value.len() == 36
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) || byte == b'-')
}

pub fn is_diagnostic_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &byte) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

pub fn sync_gateway(header: &str) -> Option<String> {
    let rest = header.strip_prefix("1.")?;
    is_hex_lower(rest, 32).then(|| rest.to_owned())
}

pub fn phone_sync(gateway: &str, phone: &str) -> Value {
    let mut hasher = Sha256::new();
    hasher.update(b"relay-phone-v1\0");
    hasher.update(gateway.as_bytes());
    hasher.update(b"\0");
    hasher.update(phone.as_bytes());
    let identity = hex::encode(hasher.finalize());
    json!({
        "version": 1,
        "gatewayId": gateway,
        "identity": identity,
    })
}

pub fn is_session_sync_path(path_only: &str) -> bool {
    if path_only == "/api/session-transfers" {
        return true;
    }
    if matches!(
        path_only,
        "/api/history-transfer/catalog"
            | "/api/history-transfer/manifest"
            | "/api/history-transfer/chunk"
            | "/api/history-transfer/content"
    ) {
        return true;
    }
    if let Some(rest) = path_only.strip_prefix("/api/sessions/")
        && let Some((uuid_part, action)) = rest.split_once('/')
        && is_relay_uuid_36(uuid_part)
        && matches!(action, "sync" | "delivery")
    {
        return true;
    }
    if let Some(rest) = path_only.strip_prefix("/api/desktop-sessions/")
        && let Some((provider, action)) = rest.split_once('/')
        && matches!(provider, "claude" | "deepseek" | "zcode" | "antigravity")
        && matches!(action, "sync" | "delivery")
    {
        return true;
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitUrl<'a> {
    pub scheme: &'a str,
    pub netloc: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub fragment: &'a str,
    pub has_scheme: bool,
    pub has_netloc: bool,
    pub has_fragment: bool,
}

pub fn split_url(value: &str) -> SplitUrl<'_> {
    let (before_frag, fragment, has_fragment) = match value.split_once('#') {
        Some((head, frag)) => (head, frag, true),
        None => (value, "", false),
    };
    let (before_query, query) = match before_frag.split_once('?') {
        Some((head, q)) => (head, q),
        None => (before_frag, ""),
    };

    let mut scheme = "";
    let mut has_scheme = false;
    let mut rest = before_query;
    if let Some((cand, after_colon)) = before_query.split_once(':')
        && !cand.is_empty()
        && cand.bytes().next().unwrap().is_ascii_alphabetic()
        && cand
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        scheme = cand;
        has_scheme = true;
        rest = after_colon;
    }

    let (netloc, path, has_netloc) = if let Some(after_slashes) = rest.strip_prefix("//") {
        match after_slashes.find('/') {
            Some(slash) => (&after_slashes[..slash], &after_slashes[slash..], true),
            None => (after_slashes, "", true),
        }
    } else {
        ("", rest, false)
    };

    SplitUrl {
        scheme,
        netloc,
        path,
        query,
        fragment,
        has_scheme,
        has_netloc,
        has_fragment,
    }
}

pub fn parse_origin_authority(netloc: &str) -> RelayResult<(String, Option<u16>)> {
    if netloc.is_empty() || netloc.contains('@') || netloc.bytes().any(|b| b.is_ascii_whitespace())
    {
        return Err(RelayError::value(
            "Relay URL must be an HTTPS origin without a path",
        ));
    }
    if let Some(after_bracket) = netloc.strip_prefix('[') {
        let Some((host, remainder)) = after_bracket.split_once(']') else {
            return Err(RelayError::value(
                "Relay URL must be an HTTPS origin without a path",
            ));
        };
        if host.is_empty() {
            return Err(RelayError::value(
                "Relay URL must be an HTTPS origin without a path",
            ));
        }
        let port = if remainder.is_empty() {
            None
        } else if let Some(port_str) = remainder.strip_prefix(':') {
            let parsed: u16 = port_str.parse().map_err(|_| {
                RelayError::value("Relay URL must be an HTTPS origin without a path")
            })?;
            if parsed == 0 {
                return Err(RelayError::value(
                    "Relay URL must be an HTTPS origin without a path",
                ));
            }
            Some(parsed)
        } else {
            return Err(RelayError::value(
                "Relay URL must be an HTTPS origin without a path",
            ));
        };
        Ok((host.to_ascii_lowercase(), port))
    } else {
        let (host, port) = match netloc.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => {
                if p.is_empty() {
                    (h, None)
                } else {
                    let parsed: u16 = p.parse().map_err(|_| {
                        RelayError::value("Relay URL must be an HTTPS origin without a path")
                    })?;
                    if parsed == 0 {
                        return Err(RelayError::value(
                            "Relay URL must be an HTTPS origin without a path",
                        ));
                    }
                    (h, Some(parsed))
                }
            }
            _ => (netloc, None),
        };
        if host.is_empty() || host.contains('/') {
            return Err(RelayError::value(
                "Relay URL must be an HTTPS origin without a path",
            ));
        }
        Ok((host.to_ascii_lowercase(), port))
    }
}

pub fn origin(value: &str, test_http: bool) -> RelayResult<String> {
    if value.is_empty() {
        return Err(RelayError::value(
            "Relay URL must be an HTTPS origin without a path",
        ));
    }
    let parsed = split_url(value);
    if !parsed.has_scheme
        || !parsed.has_netloc
        || !parsed.query.is_empty()
        || parsed.has_fragment
        || value.contains('?')
        || value.contains('#')
        || !matches!(parsed.path, "" | "/")
    {
        return Err(RelayError::value(
            "Relay URL must be an HTTPS origin without a path",
        ));
    }
    let (hostname, _) = parse_origin_authority(parsed.netloc)?;
    let scheme = parsed.scheme.to_ascii_lowercase();
    let loopback_http = test_http
        && scheme == "http"
        && matches!(hostname.as_str(), "127.0.0.1" | "localhost" | "::1");
    if scheme != "https" && !loopback_http {
        return Err(RelayError::value("Relay requires HTTPS"));
    }
    Ok(value.trim_end_matches('/').to_owned())
}

pub fn origin_host(normalized_origin: &str) -> String {
    split_url(normalized_origin).netloc.to_owned()
}

pub fn validate_discovery_endpoint(endpoint: &str) -> RelayResult<()> {
    if endpoint.is_empty() || endpoint.len() > 2048 {
        return Err(RelayError::value("Invalid discovery endpoint"));
    }
    let parsed = split_url(endpoint);
    let scheme = parsed.scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https")
        || !parsed.has_netloc
        || !parsed.path.is_empty()
        || !parsed.query.is_empty()
        || parsed.has_fragment
        || endpoint.contains('?')
        || endpoint.contains('#')
    {
        return Err(RelayError::value("Invalid discovery endpoint"));
    }
    parse_origin_authority(parsed.netloc)
        .map(|_| ())
        .map_err(|_| RelayError::value("Invalid discovery endpoint"))
}

fn is_desktop_read_action(action: &str) -> bool {
    DESKTOP_READ_BASE.contains(&action)
        || (action.starts_with("workspace") && READ_ACTIONS.contains(&action))
}

fn is_upload_subroute(action: &str, method: &str) -> bool {
    let Some(rest) = action.strip_prefix("uploads/") else {
        return false;
    };
    let expected_suffix = if method == "GET" {
        "/preview"
    } else {
        "/thumb"
    };
    let Some(uuid_part) = rest.strip_suffix(expected_suffix) else {
        return false;
    };
    is_relay_uuid_36(uuid_part)
}

pub fn validate(method: &str, path: &str, size: usize) -> RelayResult<()> {
    if path.len() > 8192 || path.chars().any(|ch| (ch as u32) < 32) {
        return Err(RelayError::value("Invalid request path"));
    }
    let parsed = split_url(path);
    if parsed.has_scheme
        || parsed.has_netloc
        || !parsed.fragment.is_empty()
        || parsed.path.contains('%')
        || path.contains('\\')
        || parsed.path.contains("//")
    {
        return Err(RelayError::value("Relative API path required"));
    }
    if !matches!(method, "GET" | "POST") || size > MAX_BODY {
        return Err(RelayError::value("Unsupported request or body too large"));
    }
    if method == "GET" && size > 0 {
        return Err(RelayError::value("GET body is not allowed"));
    }

    let p_path = parsed.path;
    let p_query = parsed.query;

    if p_path == UPDATES_PATH
        && p_query.is_empty()
        && (method == "GET" || (1..=60000).contains(&size))
    {
        return Ok(());
    }
    if p_path == CLOUD_UPDATES_PATH
        && (method == "GET" || (p_query.is_empty() && (1..=60000).contains(&size)))
    {
        return Ok(());
    }
    if p_path == "/api/session-transfers" {
        if method == "GET" && p_query.is_empty() {
            return Ok(());
        }
        return Err(RelayError::permission(
            "This operation is not available through the shared relay",
        ));
    }
    if (method == "GET"
        && matches!(
            p_path,
            "/api/history-transfer/catalog"
                | "/api/history-transfer/manifest"
                | "/api/history-transfer/chunk"
                | "/api/history-transfer/content"
        ))
        || (method == "POST" && p_path == "/api/history-transfer/manifest" && p_query.is_empty())
    {
        return Ok(());
    }
    if p_path == "/api/sessions/diagnostics" {
        if method == "GET"
            && (p_query.is_empty()
                || p_query
                    .strip_prefix("thread=")
                    .is_some_and(is_diagnostic_uuid))
        {
            return Ok(());
        }
        return Err(RelayError::permission(
            "This operation is not available through the shared relay",
        ));
    }
    if (method == "GET"
        && (p_path == "/api/mobile/update"
            || p_path
                .strip_prefix("/api/mobile/update/status/")
                .is_some_and(|sha| is_hex_lower(sha, 64))
            || p_path
                .strip_prefix("/api/mobile/update/packages/")
                .is_some_and(|sha| is_hex_lower(sha, 64))))
        || (method == "POST" && p_path == "/api/mobile/update/prepare")
    {
        return Ok(());
    }
    if p_path == "/api/sessions"
        || (matches!(p_path, "/api/projects" | "/api/mobile/events") && method == "GET")
        || (matches!(p_path, "/api/activity" | "/api/mobile/events/read") && method == "POST")
    {
        return Ok(());
    }
    if matches!(p_path, "/api/clients" | "/api/file-transfer") {
        return Ok(());
    }
    if p_path == "/api/display-preferences" && !path.contains('?') {
        return Ok(());
    }
    if p_path == "/api/clients/claude/reconnect" && method == "POST" {
        return Ok(());
    }
    if p_path == "/api/cli-access" && p_query.is_empty() {
        return Ok(());
    }
    if method == "GET"
        && matches!(
            p_path,
            "/api/desktop-sessions/deepseek/sync"
                | "/api/desktop-sessions/claude/sync"
                | "/api/desktop-sessions/zcode/sync"
                | "/api/desktop-sessions/antigravity/sync"
        )
    {
        return Ok(());
    }

    for provider in ["deepseek", "claude", "antigravity"] {
        let prefix = format!("/api/desktop-sessions/{provider}/");
        if let Some(action) = p_path.strip_prefix(&prefix) {
            if provider == "antigravity" {
                let allowed = if method == "GET" {
                    ANTIGRAVITY_GET_ACTIONS.contains(&action)
                        || action
                            .strip_prefix("images/")
                            .is_some_and(|sha| is_hex_lower(sha, 64))
                } else {
                    ANTIGRAVITY_POST_ACTIONS.contains(&action)
                };
                if allowed {
                    return Ok(());
                }
            }
            let base_allowed = if method == "GET" {
                is_desktop_read_action(action)
            } else {
                DESKTOP_WRITE_ACTIONS.contains(&action)
            };
            if base_allowed || is_upload_subroute(action, method) {
                return Ok(());
            }
        }
    }

    if let Some(rest) = p_path.strip_prefix("/api/sessions/") {
        let (uuid_part, action) = match rest.split_once('/') {
            Some((id, act)) => (id, act),
            None => (rest, ""),
        };
        if is_relay_uuid_36(uuid_part) {
            let allowed = if method == "GET" {
                READ_ACTIONS.contains(&action)
            } else {
                WRITE_ACTIONS.contains(&action)
            };
            if allowed {
                return Ok(());
            }
            if method == "GET" {
                for prefix in ["files/", "desktop-images/", "visualizations/"] {
                    if action
                        .strip_prefix(prefix)
                        .is_some_and(|sha| is_hex_lower(sha, 64))
                    {
                        return Ok(());
                    }
                }
            }
            if is_upload_subroute(action, method) {
                return Ok(());
            }
        }
    }

    Err(RelayError::permission(
        "This operation is not available through the shared relay",
    ))
}

pub fn decode(value: &str) -> RelayResult<Vec<u8>> {
    if value.len() > MAX_FRAME {
        return Err(RelayError::value("Invalid frame body"));
    }
    let decoded = STANDARD
        .decode(value.as_bytes())
        .map_err(|_| RelayError::value("Invalid frame body"))?;
    if decoded.len() > MAX_BODY {
        return Err(RelayError::value("Body exceeds relay limit"));
    }
    Ok(decoded)
}

fn is_mime_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'_' | b'!' | b'#' | b'$' | b'&' | b'^' | b'.' | b'+' | b'-'
        )
}

fn is_charset_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

pub fn content_type(value: &str) -> RelayResult<String> {
    if value.is_empty() || value.len() > 160 {
        return Err(RelayError::value("Invalid content type"));
    }
    let (essence, param) = match value.split_once(';') {
        Some((left, right)) => (left, Some(right)),
        None => (value, None),
    };
    let Some((major, minor)) = essence.split_once('/') else {
        return Err(RelayError::value("Invalid content type"));
    };
    if major.is_empty()
        || minor.is_empty()
        || !major.bytes().all(is_mime_token_char)
        || !minor.bytes().all(is_mime_token_char)
    {
        return Err(RelayError::value("Invalid content type"));
    }
    if let Some(param) = param {
        let trimmed = param.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
        let Some(charset) = trimmed.strip_prefix("charset=") else {
            return Err(RelayError::value("Invalid content type"));
        };
        if charset.is_empty() || !charset.bytes().all(is_charset_char) {
            return Err(RelayError::value("Invalid content type"));
        }
    }
    Ok(value.to_owned())
}

pub fn is_valid_etag(item: &str, allow_weak: bool) -> bool {
    let raw = if allow_weak {
        item.strip_prefix("W/").unwrap_or(item)
    } else {
        item
    };
    let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return false;
    };
    !inner
        .bytes()
        .any(|b| b == b'"' || b == b'\\' || !(32..=126).contains(&b))
}

fn is_valid_content_range(item: &str) -> bool {
    let Some(rest) = item.strip_prefix("bytes ") else {
        return false;
    };
    let Some((range_part, total)) = rest.split_once('/') else {
        return false;
    };
    if total.is_empty() || !total.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if range_part == "*" {
        return true;
    }
    let Some((start, end)) = range_part.split_once('-') else {
        return false;
    };
    !start.is_empty()
        && !end.is_empty()
        && start.bytes().all(|b| b.is_ascii_digit())
        && end.bytes().all(|b| b.is_ascii_digit())
}

pub fn download_headers(
    value: &BTreeMap<String, String>,
    response: bool,
) -> RelayResult<BTreeMap<String, String>> {
    let allowed: &[&str] = if response {
        &["ETag", "Content-Range", "Accept-Ranges", "X-Chunk-SHA256"]
    } else {
        &["Range", "If-Range"]
    };
    if value.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(RelayError::value("Invalid download headers"));
    }
    for (key, item) in value {
        if item.len() > 256
            || !item.is_ascii()
            || item.bytes().any(|byte| !(32..=126).contains(&byte))
        {
            return Err(RelayError::value("Invalid download header"));
        }
        if key == "Accept-Ranges" && !matches!(item.as_str(), "bytes" | "none") {
            return Err(RelayError::value("Invalid range support header"));
        }
        if key == "Content-Range" && !is_valid_content_range(item) {
            return Err(RelayError::value("Invalid content range"));
        }
        if key == "ETag" && !is_valid_etag(item, true) {
            return Err(RelayError::value("Invalid entity tag"));
        }
        if key == "X-Chunk-SHA256" && !is_hex_lower(item, 64) {
            return Err(RelayError::value("Invalid history chunk checksum"));
        }
    }
    Ok(value.clone())
}

pub fn download_headers_from_json(
    value: &Value,
    response: bool,
) -> RelayResult<BTreeMap<String, String>> {
    let Some(object) = value.as_object() else {
        return Err(RelayError::value("Invalid download headers"));
    };
    let mut map = BTreeMap::new();
    for (key, item) in object {
        let Some(text) = item.as_str() else {
            return Err(RelayError::value("Invalid download header"));
        };
        map.insert(key.clone(), text.to_owned());
    }
    download_headers(&map, response)
}
