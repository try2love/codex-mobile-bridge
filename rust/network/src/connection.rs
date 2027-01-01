use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

use crate::interfaces::InterfaceRow;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldValidation {
    pub field: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkValidationError {
    pub message: String,
    pub validation: Option<FieldValidation>,
}

impl NetworkValidationError {
    pub fn value(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            validation: None,
        }
    }

    pub fn field(message: impl Into<String>, field: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            validation: Some(FieldValidation {
                field: field.into(),
                connection_id: None,
            }),
        }
    }

    pub fn connection_field(
        message: impl Into<String>,
        field: impl Into<String>,
        connection_id: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            validation: Some(FieldValidation {
                field: field.into(),
                connection_id: Some(connection_id.into()),
            }),
        }
    }

    fn with_connection_id(mut self, connection_id: &str) -> Self {
        if let Some(validation) = &mut self.validation {
            validation.connection_id = Some(connection_id.to_string());
        }
        self
    }
}

impl fmt::Display for NetworkValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NetworkValidationError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSshEndpoint {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key: String,
}

pub fn default_connection_fields() -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("accessMode".into(), Value::String("lan".into()));
    map.insert("publicUrl".into(), Value::String(String::new()));
    map.insert("proxyUpstream".into(), Value::String(String::new()));
    map.insert("sshTarget".into(), Value::String(String::new()));
    map.insert("sshRemotePort".into(), Value::Number(18787.into()));
    map.insert("sshAuth".into(), Value::String("config".into()));
    map.insert("sshHost".into(), Value::String(String::new()));
    map.insert("sshPort".into(), Value::Number(22.into()));
    map.insert("sshUser".into(), Value::String(String::new()));
    map.insert("sshKeyPath".into(), Value::String(String::new()));
    map.insert("tailscaleMode".into(), Value::String("funnel".into()));
    map.insert("tailscalePort".into(), Value::Number(443.into()));
    map.insert("tailscaleNodeId".into(), Value::String(String::new()));
    map
}

pub fn origin(value: &str, scheme: &str) -> Result<String, NetworkValidationError> {
    if value.chars().any(char::is_whitespace) {
        return Err(NetworkValidationError::value("地址不能包含空白字符"));
    }
    let expected_prefix = format!("{scheme}://");
    let scheme_error = || {
        NetworkValidationError::value(format!(
            "请填写完整 {} 地址，不含路径、账号或参数",
            scheme.to_ascii_uppercase()
        ))
    };
    if value.len() < expected_prefix.len()
        || !value[..expected_prefix.len()].eq_ignore_ascii_case(&expected_prefix)
    {
        return Err(scheme_error());
    }
    if value.contains('?') || value.contains('#') {
        return Err(scheme_error());
    }
    let rest = &value[expected_prefix.len()..];
    let (raw_authority, raw_path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if !matches!(raw_path, "" | "/") || raw_authority.is_empty() || raw_authority.contains('@') {
        return Err(scheme_error());
    }
    if raw_authority.contains('%') {
        return Err(NetworkValidationError::value("地址不能包含 IPv6 区域标识"));
    }
    if raw_authority.ends_with(':') {
        return Err(NetworkValidationError::value("地址端口不正确"));
    }

    let (raw_host, port) = split_authority(raw_authority)?;
    let canonical_host = canonicalize_origin_host(raw_authority, raw_host)?;

    let parsed = Url::parse(value).map_err(|_| scheme_error())?;
    if parsed.scheme() != scheme
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !matches!(parsed.path(), "" | "/")
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(scheme_error());
    }

    let default_port = if scheme == "https" { 443 } else { 80 };
    let mut authority = if canonical_host.contains(':') {
        format!("[{canonical_host}]")
    } else {
        canonical_host.to_ascii_lowercase()
    };
    if let Some(port) = port
        && port != default_port
    {
        authority.push(':');
        authority.push_str(&port.to_string());
    }
    Ok(format!("{scheme}://{authority}"))
}

fn split_authority(raw_authority: &str) -> Result<(&str, Option<u16>), NetworkValidationError> {
    if let Some(after_open) = raw_authority.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return Err(NetworkValidationError::value(
                "请使用域名或 IP 地址；国际化域名请填写 Punycode",
            ));
        };
        let host = &after_open[..close];
        let remainder = &after_open[close + 1..];
        if remainder.is_empty() {
            return Ok((host, None));
        }
        let Some(port_text) = remainder.strip_prefix(':') else {
            return Err(NetworkValidationError::value(
                "请使用域名或 IP 地址；国际化域名请填写 Punycode",
            ));
        };
        return Ok((host, Some(parse_port(port_text)?)));
    }
    if raw_authority.contains(']') {
        return Err(NetworkValidationError::value(
            "请使用域名或 IP 地址；国际化域名请填写 Punycode",
        ));
    }
    match raw_authority.split_once(':') {
        None => Ok((raw_authority, None)),
        Some((host, port_text)) => {
            if port_text.contains(':') {
                // Unbracketed IPv6 literal such as https://2001:db8::42
                return Err(NetworkValidationError::value(
                    "请使用域名或 IP 地址；国际化域名请填写 Punycode",
                ));
            }
            Ok((host, Some(parse_port(port_text)?)))
        }
    }
}

fn parse_port(text: &str) -> Result<u16, NetworkValidationError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(NetworkValidationError::value("地址端口不正确"));
    }
    let port: u32 = text
        .parse()
        .map_err(|_| NetworkValidationError::value("地址端口不正确"))?;
    if !(1..=65535).contains(&port) {
        return Err(NetworkValidationError::value("地址端口不正确"));
    }
    Ok(port as u16)
}

fn canonicalize_origin_host(
    raw_authority: &str,
    raw_host: &str,
) -> Result<String, NetworkValidationError> {
    if raw_authority.starts_with('[') {
        let address: Ipv6Addr = raw_host.parse().map_err(|_| {
            NetworkValidationError::value("请使用域名或 IP 地址；国际化域名请填写 Punycode")
        })?;
        return Ok(address.to_string());
    }
    if let Ok(address) = raw_host.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(v4) => Ok(v4.to_string()),
            IpAddr::V6(_) => Err(NetworkValidationError::value(
                "请使用域名或 IP 地址；国际化域名请填写 Punycode",
            )),
        };
    }
    if !is_valid_ascii_hostname(raw_host) {
        return Err(NetworkValidationError::value(
            "请使用域名或 IP 地址；国际化域名请填写 Punycode",
        ));
    }
    Ok(raw_host.to_ascii_lowercase())
}

fn is_valid_ascii_hostname(host: &str) -> bool {
    let bytes = host.as_bytes();
    if bytes.is_empty() || bytes.len() > 253 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'-')
}

fn is_valid_tailscale_hostname(host: &str) -> bool {
    let Some(prefix) = host.strip_suffix(".ts.net") else {
        return false;
    };
    if prefix.is_empty() {
        return false;
    }
    prefix.split('.').all(|label| {
        let bytes = label.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 63
            && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
            && (bytes[bytes.len() - 1].is_ascii_lowercase()
                || bytes[bytes.len() - 1].is_ascii_digit())
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    })
}

fn is_valid_ssh_target(target: &str) -> bool {
    if target.len() > 253 {
        return false;
    }
    if target.is_empty() {
        return true;
    }
    let mut chars = target.chars();
    let Some(first) = chars.next() else {
        return true;
    };
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    is_word(first) && chars.all(|c| is_word(c) || matches!(c, '.' | '@' | '-'))
}

fn is_valid_ssh_host(host: &str) -> bool {
    let mut bytes = host.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-'))
}

fn is_valid_ssh_user(user: &str) -> bool {
    let mut bytes = user.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn is_valid_connection_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_tailscale_node_id(id: &str) -> bool {
    id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn is_public_global_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => is_public_global_ipv4(v4),
        IpAddr::V6(v6) => is_public_global_ipv6(v6),
    }
}

fn is_public_global_ipv4(address: Ipv4Addr) -> bool {
    let [a, b, c, d] = address.octets();
    let value = u32::from(address);
    if address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_documentation()
        || address.is_unspecified()
        || address.is_multicast()
    {
        return false;
    }
    // 0.0.0.0/8 ("This network")
    if a == 0 {
        return false;
    }
    // 100.64.0.0/10 Shared Address Space (RFC 6598)
    if a == 100 && (64..=127).contains(&b) {
        return false;
    }
    // 192.0.0.0/24 IETF Protocol Assignments (except 192.0.0.9/32, 192.0.0.10/32)
    if a == 192 && b == 0 && c == 0 && !matches!(d, 9 | 10) {
        return false;
    }
    // 192.88.99.0/24 deprecated 6to4 relay anycast (Python ipaddress treats global? keep RFC 7526 / Python check: Python 3.11+ marks 192.0.0.0/24 non-global, 198.18.0.0/15 non-global, 240.0.0.0/4 reserved)
    // 198.18.0.0/15 Benchmarking
    if a == 198 && matches!(b, 18 | 19) {
        return false;
    }
    // 240.0.0.0/4 Reserved for future use
    if (value & 0xF000_0000) == 0xF000_0000 {
        return false;
    }
    true
}

fn is_public_global_ipv6(address: Ipv6Addr) -> bool {
    if address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_unique_local()
        || address.is_unicast_link_local()
    {
        return false;
    }
    if let Some(mapped) = address.to_ipv4_mapped() {
        return is_public_global_ipv4(mapped);
    }
    let segments = address.segments();
    // 2001:db8::/32 documentation
    if segments[0] == 0x2001 && segments[1] == 0x0db8 {
        return false;
    }
    // 2001::/23 IETF Protocol Assignments (except 2001:1::1, 2001:1::2, 2001:3::/32, 2001:4:112::/48, 2001:20::/28, 2001:30::/28, 2001::/32 Teredo non-global in Python)
    if segments[0] == 0x2001 && segments[1] < 0x0200 {
        let allowed = (segments[1] == 0x0001
            && segments[2..7] == [0, 0, 0, 0, 0]
            && matches!(segments[7], 1 | 2))
            || segments[1] == 0x0003
            || (segments[1] == 0x0004 && segments[2] == 0x0112)
            || (segments[1] & 0xFFF0) == 0x0020
            || (segments[1] & 0xFFF0) == 0x0030;
        if !allowed {
            return false;
        }
    }
    // 2002::/16 6to4 is non-global in Python ipaddress; 100::/64 Discard-Only
    if segments[0] == 0x2002
        || (segments[0] == 0x0100 && segments[1..4] == [0, 0, 0])
        || (segments[0] == 0x2001 && segments[1] == 0x0002 && segments[2] == 0)
        || (segments[0] == 0x5f00)
    {
        return false;
    }
    // Reserved IETF blocks outside 2000::/3 global unicast
    (segments[0] & 0xE000) == 0x2000
}

#[derive(Default)]
struct SshConfigSection {
    patterns: Option<Vec<String>>,
    options: HashMap<String, Vec<String>>,
}

pub fn lookup_ssh_config(
    config_text: &str,
    alias: &str,
) -> Result<HashMap<String, Vec<String>>, NetworkValidationError> {
    let mut sections = vec![SshConfigSection::default()];
    for raw_line in config_text.lines() {
        let trimmed = strip_ssh_comment(raw_line).trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((key, rest)) = split_ssh_directive(trimmed) else {
            continue;
        };
        let lower = key.to_ascii_lowercase();
        if lower == "match" {
            sections.push(SshConfigSection {
                patterns: Some(Vec::new()),
                options: HashMap::new(),
            });
            continue;
        }
        if lower == "host" {
            let patterns = tokenize_ssh_args(rest);
            sections.push(SshConfigSection {
                patterns: Some(patterns),
                options: HashMap::new(),
            });
            continue;
        }
        let args = tokenize_ssh_args(rest);
        if args.is_empty() {
            continue;
        }
        let section = sections.last_mut().unwrap();
        if lower == "identityfile" {
            section.options.entry(lower).or_default().extend(args);
        } else {
            section
                .options
                .entry(lower)
                .or_insert_with(|| vec![args.join(" ")]);
        }
    }

    let mut resolved: HashMap<String, Vec<String>> = HashMap::new();
    for section in sections {
        let applies = match &section.patterns {
            None => true,
            Some(patterns) => ssh_host_patterns_match(patterns, alias),
        };
        if !applies {
            continue;
        }
        for (key, values) in section.options {
            if key == "identityfile" {
                resolved.entry(key).or_default().extend(values);
            } else {
                resolved.entry(key).or_insert(values);
            }
        }
    }
    Ok(resolved)
}

fn strip_ssh_comment(line: &str) -> &str {
    let mut in_quotes = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let idx = line.find(|c: char| c.is_ascii_whitespace() || c == '=')?;
    let key = line[..idx].trim();
    let mut rest = line[idx..].trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        rest = after_eq.trim_start();
    }
    (!key.is_empty()).then_some((key, rest))
}

fn tokenize_ssh_args(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_ascii_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn ssh_host_patterns_match(patterns: &[String], alias: &str) -> bool {
    let mut matched = false;
    for pattern in patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if ssh_glob_match(negated, alias) {
                return false;
            }
        } else if ssh_glob_match(pattern, alias) {
            matched = true;
        }
    }
    matched
}

fn ssh_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn resolve_ssh_endpoint(
    entry: &Map<String, Value>,
    ssh_config_text: Option<&str>,
    default_user: &str,
) -> Result<ResolvedSshEndpoint, NetworkValidationError> {
    let auth = entry
        .get("sshAuth")
        .and_then(Value::as_str)
        .unwrap_or("config");
    if auth != "config" {
        let port = entry.get("sshPort").and_then(strict_u16).unwrap_or(22);
        return Ok(ResolvedSshEndpoint {
            host: string_or_empty(entry.get("sshHost")),
            port,
            user: string_or_empty(entry.get("sshUser")),
            key: string_or_empty(entry.get("sshKeyPath")),
        });
    }
    let target = entry
        .get("sshTarget")
        .and_then(Value::as_str)
        .ok_or_else(|| NetworkValidationError::field("请填写服务器的 SSH 目标", "sshTarget"))?;
    let (target_user, alias) = match target.rsplit_once('@') {
        Some((user, host)) => (user, host),
        None => ("", target),
    };
    let options = match ssh_config_text {
        Some(text) => lookup_ssh_config(text, alias)?,
        None => HashMap::new(),
    };
    if options.get("proxycommand").is_some_and(|v| !v.is_empty())
        || options.get("proxyjump").is_some_and(|v| !v.is_empty())
    {
        return Err(NetworkValidationError::value(
            "此 SSH 别名使用跳板连接，请导出部署包，或改为可直连的服务器地址。",
        ));
    }
    let host = options
        .get("hostname")
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_else(|| alias.to_string());
    let port = match options.get("port").and_then(|v| v.first()) {
        Some(raw) => raw
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or_else(|| NetworkValidationError::field("SSH 端口须为 1–65535", "sshPort"))?,
        None => 22,
    };
    let mut user = if !target_user.is_empty() {
        target_user.to_string()
    } else {
        options
            .get("user")
            .and_then(|v| v.first())
            .cloned()
            .unwrap_or_default()
    };
    if user.is_empty() {
        user = default_user.to_string();
    }
    let key = options
        .get("identityfile")
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_default();
    Ok(ResolvedSshEndpoint {
        host,
        port,
        user,
        key,
    })
}

pub fn ssh_endpoint_identity(endpoint: &ResolvedSshEndpoint) -> String {
    format!("{}:{}", endpoint.host, endpoint.port)
}

pub fn server_ip_url_for_host(host: &str) -> Result<String, NetworkValidationError> {
    if host.contains('%') {
        return Err(NetworkValidationError::field(
            "手机访问地址留空时需要公网 IP，不能使用内网、回环或特殊用途地址。",
            "publicUrl",
        ));
    }
    let address: IpAddr = host.parse().map_err(|_| {
        NetworkValidationError::field(
            "手机访问地址留空时，请将 SSH 服务器地址（或别名的 HostName）填写为公网 IP；使用域名时请填写完整 HTTPS 访问地址。",
            "publicUrl",
        )
    })?;
    if !is_public_global_ip(address) {
        return Err(NetworkValidationError::field(
            "手机访问地址留空时需要公网 IP，不能使用内网、回环或特殊用途地址。",
            "publicUrl",
        ));
    }
    Ok(match address {
        IpAddr::V4(v4) => format!("https://{v4}"),
        IpAddr::V6(v6) => format!("https://[{v6}]"),
    })
}

pub fn server_ip_url(
    preferences: &Map<String, Value>,
    ssh_config_text: Option<&str>,
) -> Result<String, NetworkValidationError> {
    let endpoint = resolve_ssh_endpoint(preferences, ssh_config_text, "")?;
    server_ip_url_for_host(&endpoint.host)
}

pub fn validate_preference_entry(
    preferences: &Map<String, Value>,
    ssh_config_text: Option<&str>,
) -> Result<Map<String, Value>, NetworkValidationError> {
    let mut p = default_connection_fields();
    for (key, value) in preferences {
        p.insert(key.clone(), value.clone());
    }

    let access_mode = p
        .get("accessMode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !matches!(
        access_mode.as_str(),
        "lan" | "quick" | "cloudflare" | "server" | "nas" | "tailscale" | "external"
    ) {
        return Err(NetworkValidationError::field(
            "请选择有效的外网连接方式",
            "connection-kind",
        ));
    }

    if is_truthy(p.get("publicUrl")) {
        let raw = p
            .get("publicUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| NetworkValidationError::field("地址不能包含空白字符", "publicUrl"))?;
        let normalized = origin(raw, "https")
            .map_err(|err| NetworkValidationError::field(err.message, "publicUrl"))?;
        p.insert("publicUrl".into(), Value::String(normalized));
    }

    if is_truthy(p.get("proxyUpstream")) {
        let raw = p
            .get("proxyUpstream")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                NetworkValidationError::field("地址不能包含空白字符", "proxyUpstream")
            })?;
        let normalized = origin(raw, "http")
            .map_err(|err| NetworkValidationError::field(err.message, "proxyUpstream"))?;
        p.insert("proxyUpstream".into(), Value::String(normalized));
    }

    if access_mode == "tailscale" {
        let mode = p.get("tailscaleMode").and_then(Value::as_str).unwrap_or("");
        if !matches!(mode, "funnel" | "serve") {
            return Err(NetworkValidationError::field(
                "请选择有效的 Tailscale 访问范围。",
                "tailscaleMode",
            ));
        }
        let Some(ts_port) = p.get("tailscalePort").and_then(strict_i64) else {
            return Err(NetworkValidationError::field(
                "Tailscale HTTPS 端口只能为 443、8443 或 10000。",
                "tailscalePort",
            ));
        };
        if !matches!(ts_port, 443 | 8443 | 10000) {
            return Err(NetworkValidationError::field(
                "Tailscale HTTPS 端口只能为 443、8443 或 10000。",
                "tailscalePort",
            ));
        }
        let Some(node_id) = p.get("tailscaleNodeId").and_then(Value::as_str) else {
            return Err(NetworkValidationError::field(
                "Tailscale 设备身份无效，请重新检测。",
                "publicUrl",
            ));
        };
        if !is_valid_tailscale_node_id(node_id) {
            return Err(NetworkValidationError::field(
                "Tailscale 设备身份无效，请重新检测。",
                "publicUrl",
            ));
        }
        let public_url = string_or_empty(p.get("publicUrl"));
        if !public_url.is_empty() {
            let parsed = Url::parse(&public_url).map_err(|_| {
                NetworkValidationError::field(
                    "请通过检测读取此电脑的 Tailscale 固定地址。",
                    "publicUrl",
                )
            })?;
            let host = parsed.host_str().unwrap_or("");
            let actual_port = i64::from(parsed.port().unwrap_or(443));
            if !is_valid_tailscale_hostname(host) || actual_port != ts_port {
                return Err(NetworkValidationError::field(
                    "请通过检测读取此电脑的 Tailscale 固定地址。",
                    "publicUrl",
                ));
            }
        }
    }

    let Some(ssh_target) = p.get("sshTarget").and_then(Value::as_str) else {
        return Err(NetworkValidationError::field(
            "SSH 目标请填写已有 Host 别名或 user@hostname，不含空格和命令参数",
            "sshTarget",
        ));
    };
    if !is_valid_ssh_target(ssh_target) {
        return Err(NetworkValidationError::field(
            "SSH 目标请填写已有 Host 别名或 user@hostname，不含空格和命令参数",
            "sshTarget",
        ));
    }

    let Some(remote_port) = p.get("sshRemotePort").and_then(strict_i64) else {
        return Err(NetworkValidationError::field(
            "服务器回环端口须为 1024–65535",
            "sshRemotePort",
        ));
    };
    if !(1024..=65535).contains(&remote_port) {
        return Err(NetworkValidationError::field(
            "服务器回环端口须为 1024–65535",
            "sshRemotePort",
        ));
    }

    let public_url = string_or_empty(p.get("publicUrl"));
    if matches!(access_mode.as_str(), "nas" | "cloudflare" | "external") && public_url.is_empty() {
        return Err(NetworkValidationError::field(
            "请填写手机访问的固定 HTTPS 地址",
            "publicUrl",
        ));
    }

    let ssh_auth = p
        .get("sshAuth")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if access_mode == "server" && ssh_auth == "config" && ssh_target.is_empty() {
        return Err(NetworkValidationError::field(
            "请填写服务器的 SSH 目标",
            "sshTarget",
        ));
    }

    if access_mode == "nas" {
        let lan = is_truthy(p.get("lan"));
        let upstream = string_or_empty(p.get("proxyUpstream"));
        if !lan || upstream.is_empty() {
            return Err(NetworkValidationError::field(
                "NAS 方式需要开启局域网访问并填写 NAS 可达的电脑 HTTP 地址",
                "proxyUpstream",
            ));
        }
        let parsed = Url::parse(&upstream).map_err(|_| {
            NetworkValidationError::field(
                "NAS 方式需要开启局域网访问并填写 NAS 可达的电脑 HTTP 地址",
                "proxyUpstream",
            )
        })?;
        let upstream_port = i64::from(parsed.port().unwrap_or(80));
        let gateway_port = p.get("port").and_then(strict_i64);
        if Some(upstream_port) != gateway_port {
            return Err(NetworkValidationError::field(
                "电脑上游地址的端口须与网关监听端口一致",
                "proxyUpstream",
            ));
        }
        let loopback_host = match parsed.host() {
            Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
            Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
            None => false,
        };
        if loopback_host {
            return Err(NetworkValidationError::field(
                "NAS 上游请使用电脑的局域网地址，不能使用回环地址",
                "proxyUpstream",
            ));
        }
    }

    if !matches!(ssh_auth.as_str(), "config" | "password" | "key" | "agent") {
        return Err(NetworkValidationError::field(
            "请选择 SSH 认证方式",
            "sshAuth",
        ));
    }

    let Some(ssh_port) = p.get("sshPort").and_then(strict_i64) else {
        return Err(NetworkValidationError::field(
            "SSH 端口须为 1–65535",
            "sshPort",
        ));
    };
    if !(1..=65535).contains(&ssh_port) {
        return Err(NetworkValidationError::field(
            "SSH 端口须为 1–65535",
            "sshPort",
        ));
    }

    for key in ["sshHost", "sshUser", "sshKeyPath"] {
        let Some(text) = p.get(key).and_then(Value::as_str) else {
            return Err(NetworkValidationError::field("SSH 配置格式不正确", key));
        };
        if text.len() > 4096 || text.chars().any(|c| matches!(c, '\0' | '\n' | '\r')) {
            return Err(NetworkValidationError::field("SSH 配置格式不正确", key));
        }
    }

    if access_mode == "server" && ssh_auth != "config" {
        let ssh_host = p.get("sshHost").and_then(Value::as_str).unwrap_or("");
        if !is_valid_ssh_host(ssh_host) {
            return Err(NetworkValidationError::field(
                "请填写服务器 IP 或主机名，不含协议或路径",
                "sshHost",
            ));
        }
        let ssh_user = p.get("sshUser").and_then(Value::as_str).unwrap_or("");
        if !is_valid_ssh_user(ssh_user) {
            return Err(NetworkValidationError::field(
                "请填写有效的 SSH 用户名",
                "sshUser",
            ));
        }
        let ssh_key = p.get("sshKeyPath").and_then(Value::as_str).unwrap_or("");
        if ssh_auth == "key" && ssh_key.is_empty() {
            return Err(NetworkValidationError::field(
                "请选择本地 SSH 私钥文件",
                "sshKeyPath",
            ));
        }
    }

    if access_mode == "server" && string_or_empty(p.get("publicUrl")).is_empty() {
        let derived = server_ip_url(&p, ssh_config_text)?;
        p.insert("publicUrl".into(), Value::String(derived));
    }

    if access_mode == "cloudflare" {
        let final_url = string_or_empty(p.get("publicUrl"));
        let parsed = Url::parse(&final_url).map_err(|_| {
            NetworkValidationError::field("Cloudflare 固定隧道请使用标准 HTTPS 域名", "publicUrl")
        })?;
        if !matches!(parsed.port(), None | Some(443)) {
            return Err(NetworkValidationError::field(
                "Cloudflare 固定隧道请使用标准 HTTPS 域名",
                "publicUrl",
            ));
        }
    }

    p.insert("tunnel".into(), Value::Bool(access_mode == "quick"));
    Ok(p)
}

pub fn connections(preferences: &Map<String, Value>) -> Value {
    if let Some(existing) = preferences.get("connections") {
        return existing.clone();
    }
    let default_mode = if is_truthy(preferences.get("tunnel")) {
        "quick"
    } else {
        "lan"
    };
    let mode = preferences
        .get("accessMode")
        .and_then(Value::as_str)
        .unwrap_or(default_mode);
    if mode == "lan" {
        return Value::Array(Vec::new());
    }
    let defaults = default_connection_fields();
    let mut entry = defaults.clone();
    for key in defaults.keys() {
        if let Some(val) = preferences.get(key) {
            entry.insert(key.clone(), val.clone());
        }
    }
    entry.insert("id".into(), Value::String(format!("legacy-{mode}")));
    entry.insert("name".into(), Value::String(String::new()));
    entry.insert("enabled".into(), Value::Bool(true));
    entry.insert("accessMode".into(), Value::String(mode.to_string()));
    Value::Array(vec![Value::Object(entry)])
}

pub fn validate_connections(
    preferences: &Map<String, Value>,
    ssh_config_text: Option<&str>,
) -> Result<Vec<Map<String, Value>>, NetworkValidationError> {
    let raw_rows = connections(preferences);
    let rows = raw_rows
        .as_array()
        .ok_or_else(|| NetworkValidationError::value("连接配置须为列表"))?;

    let defaults = default_connection_fields();
    let mut result = Vec::with_capacity(rows.len());
    let mut ids = HashSet::new();
    let mut urls = HashSet::new();
    let mut forwards = HashSet::new();
    let mut quick = false;
    let mut tailscale = false;

    for row in rows {
        let Some(row_obj) = row.as_object() else {
            return Err(NetworkValidationError::value("连接配置 ID 不正确"));
        };
        let Some(id) = row_obj.get("id").and_then(Value::as_str) else {
            return Err(NetworkValidationError::value("连接配置 ID 不正确"));
        };
        if !is_valid_connection_id(id) {
            return Err(NetworkValidationError::value("连接配置 ID 不正确"));
        }
        if !ids.insert(id.to_string()) {
            return Err(NetworkValidationError::value("连接配置 ID 重复"));
        }

        let Some(enabled) = row_obj.get("enabled").and_then(Value::as_bool) else {
            return Err(NetworkValidationError::value("连接类型或开关格式不正确"));
        };
        let Some(mode) = row_obj.get("accessMode").and_then(Value::as_str) else {
            return Err(NetworkValidationError::value("连接类型或开关格式不正确"));
        };
        if !matches!(
            mode,
            "quick" | "cloudflare" | "server" | "nas" | "tailscale" | "external"
        ) {
            return Err(NetworkValidationError::value("连接类型或开关格式不正确"));
        }

        let raw_name = match row_obj.get("name") {
            None => "",
            Some(Value::String(s)) => s.as_str(),
            Some(_) => {
                return Err(NetworkValidationError::connection_field(
                    "连接名称最多 100 个字符",
                    "name",
                    id,
                ));
            }
        };
        if raw_name.chars().count() > 100 {
            return Err(NetworkValidationError::connection_field(
                "连接名称最多 100 个字符",
                "name",
                id,
            ));
        }

        let mut current = defaults.clone();
        for key in defaults.keys() {
            if let Some(val) = row_obj.get(key) {
                current.insert(key.clone(), val.clone());
            }
        }
        current.insert("id".into(), Value::String(id.to_string()));
        current.insert("name".into(), Value::String(raw_name.trim().to_string()));
        current.insert("enabled".into(), Value::Bool(enabled));
        for key in ["publicUrl", "sshTarget", "proxyUpstream"] {
            if let Some(Value::String(s)) = current.get(key) {
                current.insert(key.into(), Value::String(s.trim().to_string()));
            }
        }

        if enabled {
            let mut check_input = current.clone();
            check_input.insert(
                "lan".into(),
                preferences
                    .get("lan")
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
            );
            check_input.insert(
                "port".into(),
                preferences
                    .get("port")
                    .cloned()
                    .unwrap_or_else(|| Value::Number(8787.into())),
            );
            let checked = validate_preference_entry(&check_input, ssh_config_text)
                .map_err(|err| err.with_connection_id(id))?;
            for key in defaults.keys() {
                if let Some(val) = checked.get(key) {
                    current.insert(key.clone(), val.clone());
                }
            }
            let current_mode = string_or_empty(current.get("accessMode"));
            let current_url = string_or_empty(current.get("publicUrl"));
            if current_mode == "quick" {
                if quick {
                    return Err(NetworkValidationError::connection_field(
                        "每个网关只需启用一个临时 Cloudflare 入口；可同时启用其他连接方式",
                        "enabled",
                        id,
                    ));
                }
                quick = true;
            } else if !current_url.is_empty() && !urls.insert(current_url) {
                return Err(NetworkValidationError::connection_field(
                    "已启用的连接不能使用相同 HTTPS 地址",
                    "publicUrl",
                    id,
                ));
            }
            if current_mode == "tailscale" {
                if tailscale {
                    return Err(NetworkValidationError::connection_field(
                        "每个网关只需启用一个 Tailscale 入口。",
                        "enabled",
                        id,
                    ));
                }
                tailscale = true;
            }
            if current_mode == "server" {
                let ssh_auth = string_or_empty(current.get("sshAuth"));
                let remote_port = current
                    .get("sshRemotePort")
                    .and_then(strict_i64)
                    .unwrap_or(18787);
                let forward_key = if ssh_auth == "config" {
                    format!(
                        "target:{}:{remote_port}",
                        string_or_empty(current.get("sshTarget"))
                    )
                } else {
                    let ssh_port = current.get("sshPort").and_then(strict_i64).unwrap_or(22);
                    format!(
                        "host:{}:{ssh_port}:{remote_port}",
                        string_or_empty(current.get("sshHost"))
                    )
                };
                if !forwards.insert(forward_key) {
                    return Err(NetworkValidationError::connection_field(
                        "同一 SSH 目标的回环端口不能重复",
                        "sshRemotePort",
                        id,
                    ));
                }
            }
        }
        result.push(current);
    }

    Ok(result)
}

pub fn public_urls(preferences: &Map<String, Value>) -> Vec<String> {
    let Some(rows) = connections(preferences).as_array().cloned() else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for row in rows {
        let Some(obj) = row.as_object() else { continue };
        let enabled = is_truthy(obj.get("enabled"));
        let mode = obj.get("accessMode").and_then(Value::as_str).unwrap_or("");
        let url = string_or_empty(obj.get("publicUrl"));
        if enabled
            && matches!(
                mode,
                "server" | "nas" | "cloudflare" | "tailscale" | "external"
            )
            && !url.is_empty()
        {
            urls.push(url);
        }
    }
    urls
}

pub fn public_url(preferences: &Map<String, Value>) -> String {
    public_urls(preferences)
        .into_iter()
        .next()
        .unwrap_or_default()
}

pub fn phone_urls(
    preferences: &Map<String, Value>,
    hosts: &[String],
    quick_url: &str,
) -> Vec<String> {
    let port = preferences.get("port").and_then(strict_i64).unwrap_or(8787);
    let mut ordered = Vec::new();
    for url in public_urls(preferences) {
        push_unique(&mut ordered, url.trim_end_matches('/').to_string());
    }
    if !quick_url.is_empty() {
        push_unique(&mut ordered, quick_url.trim_end_matches('/').to_string());
    }
    for host in hosts {
        if host != "localhost" {
            push_unique(&mut ordered, format!("http://{host}:{port}"));
        }
    }
    ordered
}

pub fn select_connection(
    preferences: &Map<String, Value>,
    id: Option<&str>,
    allow_disabled: bool,
    ssh_config_text: Option<&str>,
) -> Result<Map<String, Value>, NetworkValidationError> {
    let Some(target_id) = id else {
        return Err(NetworkValidationError::value(
            "请先保存并启用需要操作的固定连接配置",
        ));
    };
    let rows = connections(preferences);
    let selected = rows
        .as_array()
        .and_then(|list| {
            list.iter().find_map(|item| {
                let obj = item.as_object()?;
                (obj.get("id").and_then(Value::as_str) == Some(target_id)).then_some(obj)
            })
        })
        .ok_or_else(|| NetworkValidationError::value("请先保存并启用需要操作的固定连接配置"))?;

    let enabled = is_truthy(selected.get("enabled"));
    let mode = selected
        .get("accessMode")
        .and_then(Value::as_str)
        .unwrap_or("");
    if (!enabled && !allow_disabled)
        || !matches!(
            mode,
            "server" | "nas" | "cloudflare" | "tailscale" | "external"
        )
    {
        return Err(NetworkValidationError::value(
            "请先保存并启用需要操作的固定连接配置",
        ));
    }
    let mut merged = selected.clone();
    if let Some(lan) = preferences.get("lan") {
        merged.insert("lan".into(), lan.clone());
    }
    if let Some(port) = preferences.get("port") {
        merged.insert("port".into(), port.clone());
    }
    validate_preference_entry(&merged, ssh_config_text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenerPlan {
    pub ipv6_listeners: Vec<Ipv6Addr>,
    pub startup_ipv4_bindings: Vec<Ipv4Addr>,
    pub lan_hosts: Vec<String>,
    pub origins: Vec<String>,
    pub tunnel_enabled: bool,
    pub requires_private_tailscale_listener: bool,
    pub primary_public_url: Option<String>,
    pub connections: Vec<Map<String, Value>>,
}

pub fn normalize_ipv6_listeners(raw: &[String]) -> Result<Vec<Ipv6Addr>, NetworkValidationError> {
    let mut result = Vec::new();
    for item in raw {
        if item.contains('%') {
            return Err(NetworkValidationError::value(
                "不支持带区域标识的 IPv6 地址",
            ));
        }
        let addr: Ipv6Addr = item
            .parse()
            .map_err(|_| NetworkValidationError::value(format!("无效的 IPv6 地址: {item}")))?;
        if !result.contains(&addr) {
            result.push(addr);
        }
    }
    Ok(result)
}

#[derive(Clone, Debug)]
pub struct ListenerPlanInput<'a> {
    pub port: u16,
    pub lan: bool,
    pub auth_mode: &'a str,
    pub listen_ipv6: &'a [String],
    pub extra_origins: &'a [String],
    pub saved_origins: &'a [String],
    pub preferences: &'a Map<String, Value>,
    pub rows: &'a [InterfaceRow],
    pub ssh_config_text: Option<&'a str>,
}

pub fn build_listener_plan(
    input: &ListenerPlanInput<'_>,
) -> Result<ListenerPlan, NetworkValidationError> {
    let ListenerPlanInput {
        port,
        lan,
        auth_mode,
        listen_ipv6,
        extra_origins,
        saved_origins,
        preferences,
        rows,
        ssh_config_text,
    } = *input;
    if port == 0 {
        return Err(NetworkValidationError::value("端口必须为 1–65535"));
    }
    if !matches!(auth_mode, "password" | "none") {
        return Err(NetworkValidationError::value(
            "auth.mode 只能为 password 或 none",
        ));
    }
    let ipv6_listeners = normalize_ipv6_listeners(listen_ipv6)?;
    if auth_mode == "none" && ipv6_listeners.iter().any(|ip| !ip.is_loopback()) {
        return Err(NetworkValidationError::value(
            "非回环 IPv6 监听需要启用网关登录验证",
        ));
    }

    let mut prefs = preferences.clone();
    prefs.insert("lan".into(), Value::Bool(lan));
    prefs.insert("port".into(), Value::Number(port.into()));
    let entries = validate_connections(&prefs, ssh_config_text)?;
    prefs.insert(
        "connections".into(),
        Value::Array(entries.iter().cloned().map(Value::Object).collect()),
    );

    if auth_mode == "none"
        && entries.iter().any(|c| {
            is_truthy(c.get("enabled"))
                && string_or_empty(c.get("accessMode")) == "tailscale"
                && string_or_empty(c.get("tailscaleMode")) == "funnel"
        })
    {
        return Err(NetworkValidationError::value(
            "Funnel 公网入口需要启用网关登录验证；手机仍可扫码配对。",
        ));
    }

    let tunnel_enabled = is_truthy(prefs.get("tunnel"))
        || entries.iter().any(|c| {
            is_truthy(c.get("enabled")) && string_or_empty(c.get("accessMode")) == "quick"
        });
    let primary_public_url = (!entries.is_empty()).then(|| public_url(&prefs));

    let mut normalized_https = BTreeSet::new();
    for candidate in saved_origins
        .iter()
        .chain(extra_origins.iter())
        .cloned()
        .chain(public_urls(&prefs))
    {
        let parsed = Url::parse(&candidate).map_err(|_| {
            NetworkValidationError::value("额外 origin 必须是完整 HTTPS 源且不能有路径")
        })?;
        if parsed.scheme() != "https"
            || parsed.host_str().is_none()
            || !parsed.path().is_empty() && parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(NetworkValidationError::value(
                "额外 origin 必须是完整 HTTPS 源且不能有路径",
            ));
        }
        if candidate.ends_with('/') {
            return Err(NetworkValidationError::value(
                "额外 origin 必须是完整 HTTPS 源且不能有路径",
            ));
        }
        normalized_https.insert(origin(&candidate, "https")?);
    }

    let resolved_bindings = crate::bindings(&Value::Object(prefs.clone()), rows)
        .map_err(NetworkValidationError::value)?;
    let mut lan_hosts = vec!["127.0.0.1".to_string(), "localhost".to_string()];
    if lan {
        for ip in resolved_bindings.iter().skip(1) {
            lan_hosts.push(ip.to_string());
        }
    }

    let mut all_origins = normalized_https;
    for host in &lan_hosts {
        all_origins.insert(format!("http://{host}:{port}"));
    }
    let mut origins: Vec<String> = all_origins.into_iter().collect();
    if ipv6_listeners.contains(&Ipv6Addr::LOCALHOST) {
        origins.push(format!("http://[::1]:{port}"));
    }

    let startup_ipv4_bindings = if lan {
        vec![Ipv4Addr::LOCALHOST]
    } else {
        resolved_bindings
    };
    let requires_private_tailscale_listener = entries.iter().any(|c| {
        is_truthy(c.get("enabled")) && string_or_empty(c.get("accessMode")) == "tailscale"
    });

    Ok(ListenerPlan {
        ipv6_listeners,
        startup_ipv4_bindings,
        lan_hosts,
        origins,
        tunnel_enabled,
        requires_private_tailscale_listener,
        primary_public_url,
        connections: entries,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DynamicOriginTracker {
    port: u16,
    owned_origins: BTreeSet<String>,
}

impl DynamicOriginTracker {
    pub fn new(port: u16, origins: &mut BTreeSet<String>, hosts: &mut BTreeSet<String>) -> Self {
        clean_legacy_http_origins(port, origins, hosts);
        Self {
            port,
            owned_origins: BTreeSet::new(),
        }
    }

    pub fn set_addresses(
        &mut self,
        addresses: &[Ipv4Addr],
        origins: &mut BTreeSet<String>,
        hosts: &mut BTreeSet<String>,
    ) {
        let new_origins: BTreeSet<String> = addresses
            .iter()
            .map(|addr| format!("http://{addr}:{}", self.port))
            .collect();
        if new_origins == self.owned_origins {
            return;
        }
        for removed in self.owned_origins.difference(&new_origins) {
            origins.remove(removed);
            if let Some(authority) = removed.strip_prefix("http://") {
                hosts.remove(authority);
            }
        }
        for added in &new_origins {
            origins.insert(added.clone());
            if let Some(authority) = added.strip_prefix("http://") {
                hosts.insert(authority.to_string());
            }
        }
        self.owned_origins = new_origins;
    }

    pub fn owned_origins(&self) -> &BTreeSet<String> {
        &self.owned_origins
    }
}

pub fn clean_legacy_http_origins(
    port: u16,
    origins: &mut BTreeSet<String>,
    hosts: &mut BTreeSet<String>,
) {
    let candidates: Vec<String> = origins.iter().cloned().collect();
    for item in candidates {
        let Ok(parsed) = Url::parse(&item) else {
            continue;
        };
        if parsed.scheme() != "http" || parsed.port() != Some(port) {
            continue;
        }
        let Some(Host::Ipv4(ip)) = parsed.host() else {
            continue;
        };
        if ip.is_loopback() {
            continue;
        }
        origins.remove(&item);
        if let Some(authority) = item.strip_prefix("http://") {
            hosts.remove(authority.trim_end_matches('/'));
        }
    }
}

pub fn validate_adaptation_setting(value: &Value) -> Result<bool, NetworkValidationError> {
    let Some(obj) = value.as_object() else {
        return Err(NetworkValidationError::value("网络变化自动恢复开关无效"));
    };
    if obj.len() != 1 {
        return Err(NetworkValidationError::value("网络变化自动恢复开关无效"));
    }
    obj.get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| NetworkValidationError::value("网络变化自动恢复开关无效"))
}

pub fn parse_saved_adaptation_setting(saved: &Value) -> bool {
    saved
        .as_object()
        .is_some_and(|obj| obj.get("enabled").is_none_or(|v| v == &Value::Bool(true)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdaptationControlRequest {
    Status,
    Set(bool),
}

pub fn parse_adaptation_control(
    value: &Value,
) -> Result<AdaptationControlRequest, NetworkValidationError> {
    let Some(obj) = value.as_object() else {
        return Err(NetworkValidationError::value("网络变化自动恢复请求无效"));
    };
    if obj.len() == 1 && obj.get("action").and_then(Value::as_str) == Some("status") {
        return Ok(AdaptationControlRequest::Status);
    }
    if obj.len() == 2
        && obj.get("action").and_then(Value::as_str) == Some("set")
        && let Some(enabled) = obj.get("enabled").and_then(Value::as_bool)
    {
        return Ok(AdaptationControlRequest::Set(enabled));
    }
    Err(NetworkValidationError::value("网络变化自动恢复请求无效"))
}

pub fn migrate_legacy_interface_records(
    config: &Value,
    profile: Option<&Value>,
    rows: &[InterfaceRow],
) -> Result<(Option<Value>, Option<Value>), String> {
    let mut records: Vec<(&str, &Value)> = vec![("config", config)];
    if let Some(profile) = profile {
        records.push(("profile", profile));
    }
    let mut new_config = None;
    let mut new_profile = None;

    for (kind, record) in &records {
        let Some(obj) = record.as_object() else {
            continue;
        };
        if obj.contains_key("lanInterfaces") {
            continue;
        }
        let Some(legacy_val) = obj.get("lanAddresses") else {
            continue;
        };
        if legacy_val.is_null() {
            continue;
        }
        let legacy = crate::selected_addresses(Some(legacy_val))?.unwrap_or_default();
        let peer_interfaces = records.iter().find_map(|(other_kind, other)| {
            if other_kind == kind {
                return None;
            }
            let other_obj = other.as_object()?;
            (other_obj.contains_key("lanInterfaces")
                && other_obj.get("lanAddresses") == Some(legacy_val))
            .then(|| other_obj.get("lanInterfaces"))
            .flatten()
        });

        let selected = if legacy.is_empty() {
            Vec::new()
        } else if let Some(peer_value) = peer_interfaces {
            crate::selected_interfaces(Some(peer_value))?.unwrap_or_default()
        } else {
            crate::migrate_addresses_to_interfaces(rows, Some(&legacy)).unwrap_or_default()
        };

        if !legacy.is_empty() && selected.is_empty() {
            continue;
        }
        let mut updated = obj.clone();
        updated.insert("lanInterfaces".into(), json!(selected));
        if *kind == "config" {
            new_config = Some(Value::Object(updated));
        } else {
            new_profile = Some(Value::Object(updated));
        }
    }

    Ok((new_config, new_profile))
}

fn string_or_empty(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or("").to_string()
}

fn strict_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

fn strict_u16(value: &Value) -> Option<u16> {
    let n = strict_i64(value)?;
    u16::try_from(n).ok()
}

fn is_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => {
            n.as_i64().is_some_and(|v| v != 0) || n.as_f64().is_some_and(|v| v != 0.0)
        }
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}
