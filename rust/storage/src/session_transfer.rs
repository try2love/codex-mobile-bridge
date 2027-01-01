//! Gateway cache namespace, one-time/time-bounded pairing and history-transfer
//! grants, route-scoped credential proofs, constant-time HMAC/SHA-256 checks,
//! and replay rejection.
use anyhow::{Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bridge_domain::{IpAccessPolicy, normalize_ip};
use rand::random;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::IpAddr,
    path::Path,
    sync::Mutex,
};
use subtle::ConstantTimeEq;
use url::Url;

pub const PAIRING_TTL_SECS: u64 = 300;
pub const PAIRING_RETENTION_SECS: u64 = 300;
pub const PAIRING_MAX_FAILURES: usize = 8;
pub const PAIRING_TOKEN_LEN: usize = 43;
pub const MAX_STATUS_IDS: usize = 64;
pub const MAX_SESSION_HOURS: u32 = 87_600;

const ROUTE_TOKEN_PREFIX: &str = "cmbroute1_";
const MAX_ROUTE_CLAIMS: usize = 32;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionSyncNamespace {
    pub version: u8,
    pub gateway_id: String,
    pub identity: String,
}

/// Keep the already deployed v1 cache namespace stable across upgrades.
pub fn session_sync_namespace(
    directory: Option<&Path>,
    machine_id: Option<&str>,
    fallback: &str,
    username: &str,
) -> SessionSyncNamespace {
    let slot = directory.map(normalize_slot_path).unwrap_or_default();
    let machine = if directory.is_some() {
        machine_id.unwrap_or("")
    } else {
        ""
    };
    let effective_machine = if machine.is_empty() {
        fallback
    } else {
        machine
    };
    let mut gateway_hasher = Sha256::new();
    gateway_hasher.update(b"gateway-v1\0");
    gateway_hasher.update(effective_machine.as_bytes());
    gateway_hasher.update(b"\0");
    gateway_hasher.update(slot.as_bytes());
    let gateway_id = hex::encode(&gateway_hasher.finalize()[..16]);

    let mut owner_hasher = Sha256::new();
    owner_hasher.update(b"cache-owner-v1\0");
    owner_hasher.update(gateway_id.as_bytes());
    owner_hasher.update(b"\0");
    owner_hasher.update(username.as_bytes());
    let identity = hex::encode(owner_hasher.finalize());

    SessionSyncNamespace {
        version: 1,
        gateway_id,
        identity,
    }
}

fn normalize_slot_path(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let raw = resolved.to_string_lossy();
    #[cfg(windows)]
    {
        let stripped = raw
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!(r"\\{rest}"));
        let cleaned = stripped
            .as_deref()
            .or_else(|| raw.strip_prefix(r"\\?\"))
            .unwrap_or(&raw);
        cleaned.replace('/', r"\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

/// Stable, opaque draft identity (`draft_identity.py::draft_identity`).
pub fn draft_identity(parts: &[&str]) -> String {
    let mut items = Vec::with_capacity(parts.len() + 1);
    items.push(serde_json::Value::String("draft-v1".to_owned()));
    for part in parts {
        items.push(serde_json::Value::String((*part).to_owned()));
    }
    let encoded = serde_json::to_vec(&items).expect("string array serializes to JSON");
    hex::encode(Sha256::digest(&encoded))
}

/// Gateway display ID derived from persisted cookie name (`Auth.gateway_id`).
pub fn gateway_display_id(cookie_name: &str) -> String {
    hex::encode(&Sha256::digest(cookie_name.as_bytes())[..16])
}

/// Validate login session lifetime in integer hours (`auth.py::session_hours`).
pub fn validate_session_hours(hours: i64) -> Result<u32> {
    ensure!(
        (0..=i64::from(MAX_SESSION_HOURS)).contains(&hours),
        "登录有效期必须为 0–87600 的整数小时"
    );
    Ok(hours as u32)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientSource {
    Direct,
    Proxy,
    Forwarded,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolvedClient {
    pub ip: IpAddr,
    pub peer: IpAddr,
    pub source: ClientSource,
}

/// Only trust forwarded IPs from a configured proxy or local HTTPS tunnel (`Auth.client`).
pub fn resolve_request_client(
    peer: &str,
    host_header: Option<&str>,
    cf_connecting_ip: Option<&str>,
    x_forwarded_for: Option<&str>,
    secure: bool,
    policy: &IpAccessPolicy,
) -> Result<ResolvedClient> {
    let peer_ip = parse_canonical_ip(peer)?;
    let is_trusted = |candidate: IpAddr| {
        let normalized = normalize_ip(candidate);
        normalized.is_loopback() || policy.is_trusted_proxy(normalized)
    };
    if secure && is_trusted(peer_ip) {
        let use_cf = host_header
            .is_some_and(|host| host.to_ascii_lowercase().ends_with(".trycloudflare.com"));
        let raw = if use_cf {
            cf_connecting_ip.filter(|value| !value.is_empty())
        } else {
            None
        }
        .or(x_forwarded_for)
        .unwrap_or("");
        let parsed_chain: std::result::Result<Vec<IpAddr>, _> = raw
            .split(',')
            .map(|part| parse_canonical_ip(part.trim()))
            .collect();
        match parsed_chain {
            Ok(chain) => {
                let mut address = peer_ip;
                for candidate in chain.into_iter().rev() {
                    if !is_trusted(address) {
                        break;
                    }
                    address = candidate;
                }
                return Ok(ResolvedClient {
                    ip: address,
                    peer: peer_ip,
                    source: ClientSource::Forwarded,
                });
            }
            Err(_) => {
                return Ok(ResolvedClient {
                    ip: peer_ip,
                    peer: peer_ip,
                    source: ClientSource::Proxy,
                });
            }
        }
    }
    Ok(ResolvedClient {
        ip: peer_ip,
        peer: peer_ip,
        source: if secure {
            ClientSource::Proxy
        } else {
            ClientSource::Direct
        },
    })
}

pub fn parse_canonical_ip(raw: &str) -> Result<IpAddr> {
    ensure!(!raw.is_empty() && !raw.contains('%'), "无效的 IP 地址");
    let parsed: IpAddr = raw.parse().map_err(|_| anyhow!("无效的 IP 地址"))?;
    Ok(normalize_ip(parsed))
}

pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().into()
}

pub fn hmac_sha256_hex(key: &str, message: &str) -> String {
    hex::encode(hmac_sha256(key.as_bytes(), message.as_bytes()))
}

pub fn verify_hmac_sha256_hex(key: &str, message: &str, expected_hex: &str) -> bool {
    if expected_hex.len() != 64
        || !expected_hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return false;
    }
    let computed = hmac_sha256_hex(key, message);
    bool::from(computed.as_bytes().ct_eq(expected_hex.as_bytes()))
}

pub fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

pub fn constant_time_eq_hex(left: &str, right: &str) -> bool {
    left.len() == right.len() && bool::from(left.as_bytes().ct_eq(right.as_bytes()))
}

/// Validate a phone-reachable HTTP/HTTPS origin (`pairing.py::phone_origin`).
pub fn phone_origin(value: &str) -> Result<String> {
    ensure!(
        !value.is_empty()
            && !value
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\'),
        "地址不可用"
    );
    let (scheme, rest) = if let Some(rest) = value.strip_prefix("http://") {
        ("http", rest)
    } else if let Some(rest) = value.strip_prefix("https://") {
        ("https", rest)
    } else {
        bail!("地址不可用");
    };
    if rest.contains('?') || rest.contains('#') {
        bail!("地址不可用");
    }
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    ensure!(
        !authority.is_empty() && !authority.contains('@') && matches!(path, "" | "/"),
        "地址不可用"
    );
    let parsed = Url::parse(value).map_err(|_| anyhow!("地址不可用"))?;
    ensure!(
        parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none(),
        "地址不可用"
    );
    if let Some(raw_port) = authority_port_str(authority) {
        let port: u16 = raw_port.parse().map_err(|_| anyhow!("地址不可用"))?;
        ensure!(port > 0, "地址不可用");
    }
    let host = parsed.host_str().ok_or_else(|| anyhow!("地址不可用"))?;
    let clean_host = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase();
    ensure!(
        !clean_host.is_empty() && !clean_host.contains('%'),
        "地址不可用"
    );
    let loopback = match clean_host.parse::<IpAddr>() {
        Ok(ip) => normalize_ip(ip).is_loopback(),
        Err(_) => clean_host == "localhost" || clean_host.ends_with(".localhost"),
    };
    ensure!(
        !loopback,
        "回环地址不能用于手机扫码，请开启局域网或外网连接"
    );
    Ok(format!("{scheme}://{authority}"))
}

fn authority_port_str(authority: &str) -> Option<&str> {
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let (_, tail) = after_bracket.split_once(']')?;
        tail.strip_prefix(':')
    } else {
        authority.rsplit_once(':').map(|(_, port)| port)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferGrantPurpose {
    #[default]
    SignIn,
    HistoryTransfer,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferGrantState {
    Active,
    Used,
    Expired,
    Revoked,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferGrant {
    pub id: String,
    pub url: String,
    pub expires: u64,
    pub state: TransferGrantState,
    pub purpose: TransferGrantPurpose,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RedeemedTransferGrant {
    pub id: String,
    pub origin: String,
    pub purpose: TransferGrantPurpose,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransferRedeemError {
    RateLimited,
    InvalidOrExpired,
}

impl std::fmt::Display for TransferRedeemError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited => formatter.write_str("尝试次数过多，请 5 分钟后再试"),
            Self::InvalidOrExpired => formatter
                .write_str("二维码已失效或已使用，请在电脑上刷新二维码，或使用账号密码登录"),
        }
    }
}

impl std::error::Error for TransferRedeemError {}

#[derive(Clone)]
struct StoredGrant {
    origin: String,
    digest: [u8; 32],
    expires: u64,
    used: bool,
    purpose: TransferGrantPurpose,
}

#[derive(Default)]
struct GrantState {
    grants: HashMap<String, StoredGrant>,
    failures: HashMap<String, Vec<u64>>,
}

/// Origin-bound, single-use, 5-minute pairing and history-transfer grant store.
/// Raw tokens are never retained in memory; verification uses constant-time SHA-256 comparison.
pub struct SessionTransferBook {
    origins: BTreeSet<String>,
    state: Mutex<GrantState>,
}

impl SessionTransferBook {
    pub fn new(origins: impl IntoIterator<Item = String>) -> Self {
        Self {
            origins: origins.into_iter().collect(),
            state: Mutex::new(GrantState::default()),
        }
    }

    pub fn set_origins(&mut self, origins: impl IntoIterator<Item = String>) {
        self.origins = origins.into_iter().collect();
    }

    pub fn create_at(
        &self,
        url: &str,
        purpose: TransferGrantPurpose,
        now: u64,
    ) -> Result<TransferGrant> {
        let origin = phone_origin(url)?;
        ensure!(self.origins.contains(&origin), "地址不可用");
        let token = URL_SAFE_NO_PAD.encode(random::<[u8; 32]>());
        let id = hex::encode(random::<[u8; 16]>());
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let expires = now.saturating_add(PAIRING_TTL_SECS);
        let suffix = match purpose {
            TransferGrantPurpose::SignIn => String::new(),
            TransferGrantPurpose::HistoryTransfer => "&transfer=local".to_owned(),
        };
        let grant_url = format!("{origin}/#pair={token}{suffix}");

        let mut state = self.state.lock().map_err(|_| anyhow!("配对授权锁已损坏"))?;
        prune_grants(&mut state.grants, now);
        // Refresh revokes the previous QR on this origin, including other purposes.
        state.grants.retain(|_, existing| existing.origin != origin);
        state.grants.insert(
            id.clone(),
            StoredGrant {
                origin,
                digest,
                expires,
                used: false,
                purpose,
            },
        );
        Ok(TransferGrant {
            id,
            url: grant_url,
            expires,
            state: TransferGrantState::Active,
            purpose,
        })
    }

    pub fn revoke_at(&self, id: &str, now: u64) -> Result<TransferGrantState> {
        let mut state = self.state.lock().map_err(|_| anyhow!("配对授权锁已损坏"))?;
        prune_grants(&mut state.grants, now);
        state.grants.remove(id);
        Ok(TransferGrantState::Revoked)
    }

    pub fn status_at(&self, id: &str, now: u64) -> Result<TransferGrantState> {
        let mut state = self.state.lock().map_err(|_| anyhow!("配对授权锁已损坏"))?;
        prune_grants(&mut state.grants, now);
        Ok(grant_status(state.grants.get(id), now))
    }

    pub fn statuses_at(
        &self,
        ids: &[String],
        now: u64,
    ) -> Result<BTreeMap<String, TransferGrantState>> {
        let mut state = self.state.lock().map_err(|_| anyhow!("配对授权锁已损坏"))?;
        prune_grants(&mut state.grants, now);
        let mut result = BTreeMap::new();
        for id in ids.iter().take(MAX_STATUS_IDS) {
            result.insert(id.clone(), grant_status(state.grants.get(id), now));
        }
        Ok(result)
    }

    pub fn exchange_at(
        &self,
        token: &str,
        origin: &str,
        address: &str,
        now: u64,
    ) -> std::result::Result<RedeemedTransferGrant, TransferRedeemError> {
        if token.len() != PAIRING_TOKEN_LEN
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(TransferRedeemError::InvalidOrExpired);
        }
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mut state = self
            .state
            .lock()
            .map_err(|_| TransferRedeemError::InvalidOrExpired)?;
        prune_grants(&mut state.grants, now);
        state.failures.retain(|_, attempts| {
            attempts
                .last()
                .is_some_and(|last| now.saturating_sub(*last) < PAIRING_TTL_SECS)
        });
        let recent = state.failures.entry(address.to_owned()).or_default();
        recent.retain(|stamp| now.saturating_sub(*stamp) < PAIRING_TTL_SECS);
        if recent.len() >= PAIRING_MAX_FAILURES {
            return Err(TransferRedeemError::RateLimited);
        }
        recent.push(now);

        let mut matched: Option<(String, String, TransferGrantPurpose)> = None;
        for (id, grant) in &mut state.grants {
            let digest_matches = bool::from(grant.digest.ct_eq(&digest));
            if digest_matches && grant.origin == origin && grant.expires > now && !grant.used {
                grant.used = true;
                matched = Some((id.clone(), grant.origin.clone(), grant.purpose));
                break;
            }
        }
        if let Some((id, matched_origin, purpose)) = matched {
            state.failures.remove(address);
            return Ok(RedeemedTransferGrant {
                id,
                origin: matched_origin,
                purpose,
            });
        }
        Err(TransferRedeemError::InvalidOrExpired)
    }

    #[cfg(test)]
    fn contains_plaintext_in_grants(&self, raw: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.grants.iter().any(|(id, grant)| {
            id.contains(raw)
                || grant.origin.contains(raw)
                || hex::encode(grant.digest).contains(raw)
        })
    }
}

fn prune_grants(grants: &mut HashMap<String, StoredGrant>, now: u64) {
    grants.retain(|_, grant| grant.expires.saturating_add(PAIRING_RETENTION_SECS) > now);
}

fn grant_status(grant: Option<&StoredGrant>, now: u64) -> TransferGrantState {
    match grant {
        Some(grant) if grant.expires > now => {
            if grant.used {
                TransferGrantState::Used
            } else {
                TransferGrantState::Active
            }
        }
        _ => TransferGrantState::Expired,
    }
}

/// Parse a `#pair=<43-char-token>[&transfer=local]` fragment strictly (`GatewayURL.swift` & `url-cases.json`).
pub fn parse_transfer_fragment(fragment: &str) -> Result<(String, TransferGrantPurpose)> {
    let stripped = fragment.strip_prefix('#').unwrap_or(fragment);
    let mut parts = stripped.split('&');
    let first = parts.next().unwrap_or("");
    let token = first
        .strip_prefix("pair=")
        .ok_or_else(|| anyhow!("无效的配对片段"))?;
    ensure!(
        token.len() == PAIRING_TOKEN_LEN
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "无效的配对令牌"
    );
    let purpose = match (parts.next(), parts.next()) {
        (None, None) => TransferGrantPurpose::SignIn,
        (Some("transfer=local"), None) => TransferGrantPurpose::HistoryTransfer,
        _ => bail!("无效的传输标记"),
    };
    Ok((token.to_owned(), purpose))
}

/// Accepted only after matching a request's approved origin and live parent (`auth.py::RouteToken`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteToken {
    value: String,
    parent: String,
}

impl RouteToken {
    pub fn new(value: impl Into<String>, parent: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            parent: parent.into(),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }

    pub fn parent_key(&self) -> &str {
        &self.parent
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteBindingState {
    #[serde(default)]
    pub route_bindings: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub route_upgrade: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_renewal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_legacy_renewal: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteClaim {
    pub digest: String,
    pub proof: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteRenewRequest {
    pub device_id: String,
    #[serde(default)]
    pub anchor: Option<String>,
    pub bindings: BTreeMap<String, RouteClaim>,
}

pub fn derive_route_token(root_token: &str, origin: &str) -> String {
    format!(
        "{ROUTE_TOKEN_PREFIX}{}",
        hmac_sha256_hex(root_token, &format!("gateway-route-v1\n{origin}"))
    )
}

pub fn derive_route_renewal_verifier(root_token: &str) -> String {
    sha256_hex(&hmac_sha256_hex(root_token, "gateway-route-renew-v1"))
}

pub fn filter_mobile_route_origins(
    published: &[String],
    allowed_origins: &BTreeSet<String>,
) -> Vec<String> {
    let mut routes = Vec::new();
    let mut seen = BTreeSet::new();
    for origin in published {
        if !allowed_origins.contains(origin) {
            continue;
        }
        let Ok(parsed) = Url::parse(origin) else {
            continue;
        };
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || !matches!(parsed.path(), "" | "/")
            || origin.ends_with('/')
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            continue;
        }
        let Some(host) = parsed.host_str() else {
            continue;
        };
        let clean_host = host
            .strip_prefix('[')
            .and_then(|inner| inner.strip_suffix(']'))
            .unwrap_or(host);
        if clean_host.eq_ignore_ascii_case("localhost") {
            continue;
        }
        let address = clean_host.parse::<IpAddr>().ok().map(normalize_ip);
        if address.is_some_and(|ip| ip.is_loopback() || ip.is_unspecified()) {
            continue;
        }
        let eligible = match parsed.scheme() {
            "https" => true,
            "http" => address.is_some_and(is_private_ip),
            _ => false,
        };
        if eligible && seen.insert(origin.clone()) {
            routes.push(origin.clone());
        }
    }
    routes
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

impl RouteBindingState {
    /// Update root-login derived bindings for the active endpoints (`ConnectionDiscovery.mobile_routes`).
    pub fn sync_root_token(&mut self, root_token: &str, endpoints: &[String]) -> bool {
        let verifier = derive_route_renewal_verifier(root_token);
        let current: BTreeMap<String, String> = endpoints
            .iter()
            .map(|origin| {
                (
                    origin.clone(),
                    sha256_hex(&derive_route_token(root_token, origin)),
                )
            })
            .collect();
        if current != self.route_bindings || self.route_renewal.as_deref() != Some(&verifier) {
            self.route_legacy_renewal = None;
            self.replace_bindings(current);
            self.route_renewal = Some(verifier);
            return true;
        }
        false
    }

    pub fn unbound_endpoints(&self, endpoints: &[String]) -> Vec<String> {
        endpoints
            .iter()
            .filter(|url| !self.route_bindings.contains_key(*url))
            .cloned()
            .collect()
    }

    fn replace_bindings(&mut self, current: BTreeMap<String, String>) {
        self.route_upgrade = current
            .iter()
            .filter_map(|(target, digest)| {
                let authority = target.strip_prefix("https://")?;
                let old = format!("http://{authority}");
                let previous = match self.route_bindings.get(target) {
                    None if !current.contains_key(&old) => self.route_bindings.get(&old),
                    Some(same) if same == digest => self.route_upgrade.get(target),
                    _ => None,
                }?;
                Some((target.clone(), previous.clone()))
            })
            .collect();
        self.route_bindings = current;
    }

    /// Keep the old credential only for an in-place HTTP to HTTPS transition.
    pub fn route_digests(&self, target: &str, device_bound: bool) -> [Option<&str>; 2] {
        if let Some(value) = self.route_bindings.get(target) {
            let alias = if device_bound {
                self.route_upgrade.get(target).map(String::as_str)
            } else {
                None
            };
            return [Some(value), alias];
        }
        let previous = target
            .strip_prefix("https://")
            .map(|authority| format!("http://{authority}"));
        [
            previous
                .as_ref()
                .and_then(|origin| self.route_bindings.get(origin))
                .map(String::as_str),
            None,
        ]
    }

    /// Resolve a `cmbroute1_...` cookie to a parent-scoped `RouteToken` in constant time.
    pub fn resolve_route_cookie(
        &self,
        parent_key: &str,
        cookie_value: &str,
        target_origin: &str,
    ) -> Option<RouteToken> {
        if !cookie_value.starts_with(ROUTE_TOKEN_PREFIX) {
            return None;
        }
        let digest = sha256_hex(cookie_value);
        self.route_digests(target_origin, true)
            .into_iter()
            .flatten()
            .any(|stored| constant_time_eq_hex(stored, &digest))
            .then(|| RouteToken::new(cookie_value, parent_key))
    }

    /// Authorize exact new route origins from a signed phone renewal statement (`ConnectionDiscovery.renew`).
    pub fn renew_from_route_token(
        &mut self,
        route_token: &RouteToken,
        gateway_id: &str,
        allowed_endpoints: &[String],
        request: &RouteRenewRequest,
    ) -> Result<bool> {
        ensure!(
            request.device_id == gateway_id
                && (1..=MAX_ROUTE_CLAIMS).contains(&request.bindings.len()),
            "无效的信道绑定"
        );
        let allowed: BTreeSet<&str> = allowed_endpoints.iter().map(String::as_str).collect();
        let mut verifier = self
            .route_renewal
            .clone()
            .or_else(|| self.route_legacy_renewal.clone());
        if verifier.is_none()
            && let Some(anchor) = request.anchor.as_deref()
            && let Some(anchor_digest) = self.route_bindings.get(anchor)
            && !constant_time_eq_hex(anchor_digest, &sha256_hex(route_token.as_str()))
        {
            verifier = Some(anchor_digest.clone());
        }
        let verifier = verifier.ok_or_else(|| anyhow!("请重新验证原网关绑定"))?;
        ensure!(
            request
                .bindings
                .keys()
                .all(|url| allowed.contains(url.as_str())),
            "请重新验证原网关绑定"
        );

        let mut proposed: BTreeMap<String, String> = self
            .route_bindings
            .iter()
            .filter(|(url, _)| allowed.contains(url.as_str()))
            .map(|(url, digest)| (url.clone(), digest.clone()))
            .collect();

        for (url, claim) in &request.bindings {
            ensure!(is_lower_hex_64(&claim.digest), "信道凭据格式无效");
            if let Some(existing) = proposed.get(url) {
                ensure!(
                    constant_time_eq_hex(existing, &claim.digest),
                    "信道绑定身份已变化"
                );
            }
            let message = format!("route-grant-v1\n{gateway_id}\n{url}\n{}", claim.digest);
            ensure!(
                verify_hmac_sha256_hex(&verifier, &message, &claim.proof),
                "信道绑定验证失败"
            );
            proposed.insert(url.clone(), claim.digest.clone());
        }

        if proposed != self.route_bindings {
            if self.route_renewal.is_none() {
                self.route_legacy_renewal = Some(verifier);
            }
            self.replace_bindings(proposed);
            return Ok(true);
        }
        Ok(false)
    }

    /// Prove gateway identity for a challenge bound to `(device_id, target, challenge)` (`ConnectionDiscovery.prove`).
    pub fn prove_challenge(
        &self,
        parent_key: &str,
        identifier: &str,
        challenge: &str,
        target: &str,
        device_id: &str,
    ) -> Result<Option<String>> {
        ensure!(
            is_lower_hex_64(identifier) && is_lower_hex_64(challenge),
            "Invalid identity challenge"
        );
        for candidate in [
            Some(parent_key),
            self.route_bindings.get(target).map(String::as_str),
        ]
        .into_iter()
        .flatten()
        {
            let candidate_id = sha256_hex(candidate);
            if constant_time_eq_hex(&candidate_id, identifier) {
                let message = format!("{device_id}\n{target}\n{challenge}");
                return Ok(Some(hmac_sha256_hex(candidate, &message)));
            }
        }
        Ok(None)
    }
}

pub fn shared_relay_discovery_key(device_token: &str, session_key: &str) -> String {
    hmac_sha256_hex(device_token, &format!("discovery:{session_key}"))
}

pub fn shared_relay_discovery_grant(device_token: &str, session_key: &str) -> String {
    sha256_hex(&shared_relay_discovery_key(device_token, session_key))
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryTransferSelection {
    pub ids: Vec<String>,
    pub all: bool,
    pub estimate: bool,
    pub clients: Vec<String>,
    pub priority_session: Option<String>,
    pub batch_records: bool,
}

const HISTORY_PROVIDERS: [&str; 5] = ["codex", "claude", "deepseek", "zcode", "antigravity"];

/// Validate history transfer start requests (`HistoryTransfer.start`).
pub fn parse_history_transfer_selection(
    body: &serde_json::Value,
) -> Result<HistoryTransferSelection> {
    let object = body.as_object().ok_or_else(|| anyhow!("传输选择无效"))?;
    for key in object.keys() {
        ensure!(
            matches!(
                key.as_str(),
                "ids" | "all" | "estimate" | "clients" | "prioritySession" | "batchRecords"
            ),
            "传输选择无效"
        );
    }
    let estimate = match object.get("estimate") {
        Some(value) => value.as_bool().ok_or_else(|| anyhow!("传输选择无效"))?,
        None => false,
    };
    let batch_records = match object.get("batchRecords") {
        Some(value) => value.as_bool().ok_or_else(|| anyhow!("传输选择无效"))?,
        None => false,
    };
    let all = match object.get("all") {
        Some(value) => {
            let flag = value.as_bool().ok_or_else(|| anyhow!("传输选择无效"))?;
            ensure!(flag, "传输选择无效");
            true
        }
        None => false,
    };
    let priority_session = match object.get("prioritySession") {
        Some(serde_json::Value::Null) | None => None,
        Some(value) => {
            let text = value.as_str().ok_or_else(|| anyhow!("传输选择无效"))?;
            ensure!(text.len() <= 4096, "传输选择无效");
            Some(text.to_owned())
        }
    };
    let clients = match object.get("clients") {
        None => Vec::new(),
        Some(value) => {
            let list = value.as_array().ok_or_else(|| anyhow!("传输选择无效"))?;
            let mut out = Vec::with_capacity(list.len());
            for item in list {
                let name = item.as_str().ok_or_else(|| anyhow!("传输选择无效"))?;
                ensure!(HISTORY_PROVIDERS.contains(&name), "传输选择无效");
                out.push(name.to_owned());
            }
            out
        }
    };
    let ids = if all {
        ensure!(!object.contains_key("ids"), "传输选择无效");
        Vec::new()
    } else {
        let raw_ids = object
            .get("ids")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| anyhow!("传输选择无效"))?;
        ensure!(!raw_ids.is_empty(), "传输选择无效");
        let mut seen = BTreeSet::new();
        let mut deduped = Vec::with_capacity(raw_ids.len());
        for item in raw_ids {
            let id = item.as_str().ok_or_else(|| anyhow!("传输选择无效"))?;
            ensure!(is_lower_hex_64(id), "传输选择无效");
            if seen.insert(id.to_owned()) {
                deduped.push(id.to_owned());
            }
        }
        deduped
    };

    Ok(HistoryTransferSelection {
        ids,
        all,
        estimate,
        clients,
        priority_session,
        batch_records,
    })
}

/// Authorize a manifest record exclusively to its authenticated transfer owner (`HistoryTransfer._manifest`).
pub fn authorize_history_manifest_owner(manifest_owner: &str, requester_owner: &str) -> Result<()> {
    ensure!(
        is_lower_hex_64(manifest_owner)
            && is_lower_hex_64(requester_owner)
            && constant_time_eq_hex(manifest_owner, requester_owner),
        "找不到这次传输"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    const ORIGIN: &str = "http://192.0.2.1:8787";

    #[test]
    fn replay_refresh_origin_and_grant_lifecycle() {
        let book = SessionTransferBook::new([ORIGIN.into(), "https://example.com".into()]);
        let now = 1_700_000_000;
        let first = book
            .create_at(ORIGIN, TransferGrantPurpose::SignIn, now)
            .unwrap();
        let (token, purpose) =
            parse_transfer_fragment(first.url.split_once('#').unwrap().1).unwrap();
        assert_eq!(purpose, TransferGrantPurpose::SignIn);

        // Wrong origin is rejected without consuming the grant.
        assert_eq!(
            book.exchange_at(&token, "https://example.com", "client", now),
            Err(TransferRedeemError::InvalidOrExpired)
        );

        // Exact origin redeems once and transitions status to Used.
        let redeemed = book.exchange_at(&token, ORIGIN, "client", now).unwrap();
        assert_eq!(redeemed.id, first.id);
        assert_eq!(redeemed.origin, ORIGIN);
        assert_eq!(redeemed.purpose, TransferGrantPurpose::SignIn);
        assert_eq!(
            book.exchange_at(&token, ORIGIN, "client", now),
            Err(TransferRedeemError::InvalidOrExpired)
        );
        assert_eq!(
            book.status_at(&first.id, now).unwrap(),
            TransferGrantState::Used
        );

        // Refreshing on the same origin revokes the preceding QR code.
        let old = book
            .create_at(ORIGIN, TransferGrantPurpose::HistoryTransfer, now)
            .unwrap();
        let fresh = book
            .create_at(ORIGIN, TransferGrantPurpose::HistoryTransfer, now)
            .unwrap();
        let (old_token, old_purpose) =
            parse_transfer_fragment(old.url.split_once('#').unwrap().1).unwrap();
        assert_eq!(old_purpose, TransferGrantPurpose::HistoryTransfer);
        let (fresh_token, fresh_purpose) =
            parse_transfer_fragment(fresh.url.split_once('#').unwrap().1).unwrap();
        assert_eq!(fresh_purpose, TransferGrantPurpose::HistoryTransfer);

        assert_eq!(
            book.exchange_at(&old_token, ORIGIN, "client", now),
            Err(TransferRedeemError::InvalidOrExpired)
        );
        let redeemed_fresh = book
            .exchange_at(&fresh_token, ORIGIN, "client", now)
            .unwrap();
        assert_eq!(
            redeemed_fresh.purpose,
            TransferGrantPurpose::HistoryTransfer
        );
    }

    #[test]
    fn expiry_revoke_restart_and_hash_only_storage() {
        let book = SessionTransferBook::new([ORIGIN.into()]);
        let now = 1_700_000_000;
        let grant = book
            .create_at(ORIGIN, TransferGrantPurpose::SignIn, now)
            .unwrap();
        let (raw, _) = parse_transfer_fragment(grant.url.split_once('#').unwrap().1).unwrap();
        assert!(!book.contains_plaintext_in_grants(&raw));

        // Expired token cannot be redeemed and reports Expired.
        assert_eq!(
            book.exchange_at(&raw, ORIGIN, "client", grant.expires + 1),
            Err(TransferRedeemError::InvalidOrExpired)
        );
        assert_eq!(
            book.status_at(&grant.id, grant.expires + 1).unwrap(),
            TransferGrantState::Expired
        );

        // Explicit revocation invalidates before expiry.
        let fresh = book
            .create_at(ORIGIN, TransferGrantPurpose::SignIn, now)
            .unwrap();
        let (fresh_raw, _) = parse_transfer_fragment(fresh.url.split_once('#').unwrap().1).unwrap();
        assert_eq!(
            book.revoke_at(&fresh.id, now).unwrap(),
            TransferGrantState::Revoked
        );
        assert_eq!(
            book.exchange_at(&fresh_raw, ORIGIN, "client", now),
            Err(TransferRedeemError::InvalidOrExpired)
        );

        // New instance (restart) has no in-memory grants.
        let restarted = SessionTransferBook::new([ORIGIN.into()]);
        assert_eq!(
            restarted.exchange_at(&raw, ORIGIN, "new-client", now),
            Err(TransferRedeemError::InvalidOrExpired)
        );
    }

    #[test]
    fn concurrent_redemption_has_exactly_one_winner() {
        let book = Arc::new(SessionTransferBook::new([ORIGIN.into()]));
        let now = 1_700_000_000;
        let grant = book
            .create_at(ORIGIN, TransferGrantPurpose::SignIn, now)
            .unwrap();
        let (token, _) = parse_transfer_fragment(grant.url.split_once('#').unwrap().1).unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(12));
        let mut threads = Vec::new();
        for index in 0..12 {
            let book = Arc::clone(&book);
            let barrier = Arc::clone(&barrier);
            let token = token.clone();
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                book.exchange_at(&token, ORIGIN, &format!("client-{index}"), now)
                    .is_ok()
            }));
        }
        let winners: usize = threads
            .into_iter()
            .map(|handle| usize::from(handle.join().unwrap()))
            .sum();
        assert_eq!(winners, 1);
    }

    #[test]
    fn multiple_entries_independent_and_guesses_rate_limited() {
        let book = SessionTransferBook::new([ORIGIN.into(), "https://example.com".into()]);
        let now = 1_700_000_000;
        let lan = book
            .create_at(ORIGIN, TransferGrantPurpose::SignIn, now)
            .unwrap();
        let public = book
            .create_at("https://example.com", TransferGrantPurpose::SignIn, now)
            .unwrap();
        book.revoke_at(&lan.id, now).unwrap();

        let (public_token, _) =
            parse_transfer_fragment(public.url.split_once('#').unwrap().1).unwrap();
        assert!(
            book.exchange_at(&public_token, "https://example.com", "client", now)
                .is_ok()
        );

        let guess = "x".repeat(43);
        for _ in 0..8 {
            assert_eq!(
                book.exchange_at(&guess, ORIGIN, "attacker", now),
                Err(TransferRedeemError::InvalidOrExpired)
            );
        }
        let ninth = book.exchange_at(&guess, ORIGIN, "attacker", now);
        assert_eq!(ninth, Err(TransferRedeemError::RateLimited));
        assert!(ninth.unwrap_err().to_string().contains('5'));

        // Window expiry lifts rate limit after 300s.
        assert_eq!(
            book.exchange_at(&guess, ORIGIN, "attacker", now + 301),
            Err(TransferRedeemError::InvalidOrExpired)
        );

        for invalid_url in [
            "http://localhost:8787",
            "http://127.0.0.1",
            "http://[::1]",
            "https://a.localhost",
            "https://evil.test",
            "http://192.0.2.1:8787/?token=abc",
            "http://user:pass@192.0.2.1:8787",
            "ftp://192.0.2.1:8787",
        ] {
            assert!(
                book.create_at(invalid_url, TransferGrantPurpose::SignIn, now)
                    .is_err(),
                "expected {invalid_url} to fail"
            );
        }
    }

    #[test]
    fn transfer_fragment_parser_matches_mobile_url_contract() {
        let token = "A".repeat(43);
        assert_eq!(
            parse_transfer_fragment(&format!("#pair={token}")).unwrap(),
            (token.clone(), TransferGrantPurpose::SignIn)
        );
        assert_eq!(
            parse_transfer_fragment(&format!("#pair={token}&transfer=local")).unwrap(),
            (token.clone(), TransferGrantPurpose::HistoryTransfer)
        );
        for rejected in [
            format!("#pair={token}&transfer=local&transfer=local"),
            format!("#pair={token}&transfer=remote"),
            "#transfer=local".to_owned(),
            format!("#pair={token}%26transfer=local"),
            "#pair=short".to_owned(),
            "#other=secret".to_owned(),
        ] {
            assert!(
                parse_transfer_fragment(&rejected).is_err(),
                "expected {rejected} to be rejected"
            );
        }
    }

    #[test]
    fn upgrade_keeps_deployed_cache_gateway_and_owner_namespace() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let slot = normalize_slot_path(temp.path());
        let expected_gateway = hex::encode(
            &Sha256::digest(format!("gateway-v1\0synthetic-machine-id\0{slot}").as_bytes())[..16],
        );
        let expected_identity = hex::encode(Sha256::digest(
            format!("cache-owner-v1\0{expected_gateway}\0fixture").as_bytes(),
        ));

        let computed = session_sync_namespace(
            Some(temp.path()),
            Some("synthetic-machine-id"),
            "fallback-cookie",
            "fixture",
        );
        assert_eq!(
            computed,
            SessionSyncNamespace {
                version: 1,
                gateway_id: expected_gateway,
                identity: expected_identity,
            }
        );
        assert_eq!(computed.gateway_id.len(), 32);
        assert_eq!(computed.identity.len(), 64);

        let ephemeral_a = session_sync_namespace(None, Some("ignored"), "cookie-a", "alpha");
        let ephemeral_b = session_sync_namespace(None, Some("ignored"), "cookie-b", "alpha");
        assert_ne!(ephemeral_a.gateway_id, ephemeral_b.gateway_id);
        Ok(())
    }

    #[test]
    fn draft_and_display_gateway_identities_follow_cookie_namespace_and_login() {
        let cookie = "codex_mobile_session_0123456789abcdef01234567";
        let id = gateway_display_id(cookie);
        assert_eq!(id.len(), 32);
        assert_eq!(id, gateway_display_id(cookie));
        assert_ne!(id, gateway_display_id("codex_mobile_session_different"));

        let draft_a = draft_identity(&["gateway", cookie, "admin"]);
        let draft_b = draft_identity(&["gateway", cookie, "another login"]);
        assert_eq!(draft_a.len(), 64);
        assert_ne!(draft_a, draft_b);
    }

    #[test]
    fn client_headers_cannot_override_untrusted_peer_and_session_hours_are_bounded() {
        assert_eq!(validate_session_hours(0).unwrap(), 0);
        assert_eq!(validate_session_hours(12).unwrap(), 12);
        assert_eq!(validate_session_hours(87_600).unwrap(), 87_600);
        assert!(validate_session_hours(-1).is_err());
        assert!(validate_session_hours(87_601).is_err());

        let mut policy = IpAccessPolicy::default();
        // Untrusted peer ignores XFF and CF-Connecting-IP even when secure=true.
        let untrusted = resolve_request_client(
            "192.0.2.1",
            Some("example.com"),
            Some("192.0.2.88"),
            Some("192.0.2.77"),
            true,
            &policy,
        )
        .unwrap();
        assert_eq!(untrusted.ip.to_string(), "192.0.2.1");
        assert_eq!(untrusted.source, ClientSource::Proxy);

        // Non-secure loopback ignores XFF.
        let insecure = resolve_request_client(
            "127.0.0.1",
            Some("example.com"),
            Some("192.0.2.88"),
            Some("192.0.2.77"),
            false,
            &policy,
        )
        .unwrap();
        assert_eq!(insecure.ip.to_string(), "127.0.0.1");
        assert_eq!(insecure.source, ClientSource::Direct);

        // Secure loopback walks right-to-left stopping at first untrusted hop.
        let forwarded = resolve_request_client(
            "127.0.0.1",
            Some("example.com"),
            Some("192.0.2.88"),
            Some("192.0.2.99, 192.0.2.7"),
            true,
            &policy,
        )
        .unwrap();
        assert_eq!(forwarded.ip.to_string(), "192.0.2.7");
        assert_eq!(forwarded.source, ClientSource::Forwarded);

        // Configured trusted proxy can forward to client IP.
        policy.trusted_proxies = vec!["192.0.2.1".parse().unwrap()];
        let via_proxy = resolve_request_client(
            "192.0.2.1",
            Some("example.com"),
            Some("192.0.2.88"),
            Some("192.0.2.99, 192.0.2.7"),
            true,
            &policy,
        )
        .unwrap();
        assert_eq!(via_proxy.ip.to_string(), "192.0.2.7");

        // Cloudflare Quick Tunnel uses CF-Connecting-IP only on *.trycloudflare.com.
        let cf = resolve_request_client(
            "127.0.0.1",
            Some("test.trycloudflare.com"),
            Some("192.0.2.88"),
            Some("192.0.2.7"),
            true,
            &policy,
        )
        .unwrap();
        assert_eq!(cf.ip.to_string(), "192.0.2.88");

        // IPv4-mapped IPv6 normalizes to IPv4.
        let mapped =
            resolve_request_client("::ffff:192.0.2.7", None, None, None, false, &policy).unwrap();
        assert_eq!(mapped.ip.to_string(), "192.0.2.7");

        // Malformed XFF falls back to peer with Proxy source.
        let malformed = resolve_request_client(
            "127.0.0.1",
            Some("example.com"),
            None,
            Some("invalid"),
            true,
            &policy,
        )
        .unwrap();
        assert_eq!(malformed.ip.to_string(), "127.0.0.1");
        assert_eq!(malformed.source, ClientSource::Proxy);
    }

    #[test]
    fn route_tokens_are_scoped_to_one_origin_and_renewable_with_hmac_proof() -> Result<()> {
        let root_secret = "root-session-token-fixture";
        let parent_key = sha256_hex(root_secret);
        let gateway_id = "0123456789abcdef0123456789abcdef";
        let lan = "http://192.168.1.7:8788".to_owned();
        let old_https = "https://old.example.com".to_owned();
        let new_https = "https://new.example.com".to_owned();

        let allowed_initial = BTreeSet::from([
            lan.clone(),
            old_https.clone(),
            "http://127.0.0.1:8788".into(),
            "http://8.8.8.8:8788".into(),
        ]);
        let endpoints = filter_mobile_route_origins(
            &[
                old_https.clone(),
                lan.clone(),
                "http://127.0.0.1:8788".into(),
                "http://8.8.8.8:8788".into(),
            ],
            &allowed_initial,
        );
        assert_eq!(endpoints, vec![old_https.clone(), lan.clone()]);

        let mut state = RouteBindingState::default();
        assert!(state.sync_root_token(root_secret, &endpoints));
        assert!(!state.sync_root_token(root_secret, &endpoints));

        let lan_token = derive_route_token(root_secret, &lan);
        let lan_key = sha256_hex(&lan_token);
        let lan_ident = sha256_hex(&lan_key);
        let nonce = "a".repeat(64);
        assert_eq!(
            state
                .prove_challenge(&parent_key, &lan_ident, &nonce, &lan, gateway_id)?
                .as_deref(),
            Some(hmac_sha256_hex(
                &lan_key,
                &format!("{gateway_id}\n{lan}\n{nonce}")
            ))
            .as_deref()
        );
        assert_eq!(
            state.prove_challenge(&parent_key, &lan_ident, &nonce, &old_https, gateway_id)?,
            None
        );

        let child = state
            .resolve_route_cookie(&parent_key, &lan_token, &lan)
            .expect("LAN route token resolves on LAN");
        assert_eq!(child.parent_key(), parent_key);
        assert!(
            state
                .resolve_route_cookie(&parent_key, &lan_token, &old_https)
                .is_none()
        );

        // Quick URL rotates from old_https to new_https after restart.
        let updated_endpoints = vec![new_https.clone(), lan.clone()];
        assert_eq!(
            state.unbound_endpoints(&updated_endpoints),
            vec![new_https.clone()]
        );

        let new_token = derive_route_token(root_secret, &new_https);
        let new_digest = sha256_hex(&new_token);
        let msg = format!("route-grant-v1\n{gateway_id}\n{new_https}\n{new_digest}");

        // Forged proof signed with LAN route key instead of renewal verifier must fail.
        let forged = RouteRenewRequest {
            device_id: gateway_id.into(),
            anchor: Some(old_https.clone()),
            bindings: BTreeMap::from([(
                new_https.clone(),
                RouteClaim {
                    digest: new_digest.clone(),
                    proof: hmac_sha256_hex(&lan_key, &msg),
                },
            )]),
        };
        assert!(
            state
                .renew_from_route_token(&child, gateway_id, &updated_endpoints, &forged)
                .is_err()
        );

        // Valid proof signed with renewal verifier binds new_https and retires old_https.
        let verifier = derive_route_renewal_verifier(root_secret);
        let valid = RouteRenewRequest {
            device_id: gateway_id.into(),
            anchor: Some(old_https.clone()),
            bindings: BTreeMap::from([(
                new_https.clone(),
                RouteClaim {
                    digest: new_digest,
                    proof: hmac_sha256_hex(&verifier, &msg),
                },
            )]),
        };
        assert!(state.renew_from_route_token(&child, gateway_id, &updated_endpoints, &valid)?);
        assert!(
            state
                .resolve_route_cookie(&parent_key, &new_token, &new_https)
                .is_some()
        );
        assert!(
            state
                .resolve_route_cookie(&parent_key, &new_token, &lan)
                .is_none()
        );
        let old_token = derive_route_token(root_secret, &old_https);
        assert!(
            state
                .resolve_route_cookie(&parent_key, &old_token, &old_https)
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn shared_relay_discovery_and_history_transfer_authorization_contracts() {
        let grant = shared_relay_discovery_grant("fixture-device-secret", &"a".repeat(64));
        assert_eq!(grant.len(), 64);
        assert!(!grant.contains("fixture-device-secret"));

        let id1 = "a".repeat(64);
        let id2 = "b".repeat(64);
        let selection = parse_history_transfer_selection(&json!({
            "ids": [id1, id2, id1],
            "estimate": true,
            "batchRecords": true,
            "prioritySession": "thread-1",
        }))
        .unwrap();
        assert_eq!(selection.ids.len(), 2);
        assert!(selection.estimate);
        assert!(selection.batch_records);

        let all_selection = parse_history_transfer_selection(&json!({
            "all": true,
            "clients": ["codex", "claude"],
        }))
        .unwrap();
        assert!(all_selection.all);
        assert!(all_selection.ids.is_empty());

        for bad in [
            json!({"all": false}),
            json!({"all": true, "ids": ["a".repeat(64)]}),
            json!({"ids": []}),
            json!({"ids": ["not-a-hash"]}),
            json!({"all": true, "clients": ["unknown"]}),
            json!({"all": true, "unexpected": 1}),
        ] {
            assert!(parse_history_transfer_selection(&bad).is_err());
        }

        let owner_a = "1".repeat(64);
        let owner_b = "2".repeat(64);
        assert!(authorize_history_manifest_owner(&owner_a, &owner_a).is_ok());
        assert!(authorize_history_manifest_owner(&owner_a, &owner_b).is_err());
        assert!(authorize_history_manifest_owner("short", "short").is_err());
    }
}
