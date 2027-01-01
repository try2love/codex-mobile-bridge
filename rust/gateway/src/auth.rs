use anyhow::Context;
use axum::http::HeaderMap;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bridge_domain::IpAccessPolicy;
use bridge_storage::device_info::{
    DeviceInfo, describe_device, refresh_device, validate_device_name,
};
use bridge_storage::session_transfer::{
    PAIRING_MAX_FAILURES, PAIRING_TOKEN_LEN, PAIRING_TTL_SECS, RouteBindingState,
    gateway_display_id,
};
use bridge_storage::{AuthStateStore, Profile, TransferUsageRecord, TransferUsageStore, secret};
use serde::{Deserialize, Serialize, de::Deserializer, de::Error as DeError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::sync::{Semaphore, watch};
use uuid::Uuid;

mod device;
pub(crate) use device::DeviceRequest;

const MAX_FAILURE_ADDRESSES: usize = 256;

pub(crate) enum LoginProof<'a> {
    VerifiedPassword,
    CloudWeb { expires: u64 },
    CloudMobile { expires: u64 },
    Pair { token: &'a str, origin: &'a str },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LoginFailure {
    Denied,
    PairLimited,
    Full,
    Storage,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Pairing {
    Create { url: String },
    Revoke { id: Uuid },
    Status { ids: Vec<Uuid> },
}

/// Only the interactive console needs the link. The service accepts the
/// verifier for an origin it already serves and never returns the bearer.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingProof {
    pub(crate) origin: String,
    digest: [u8; 32],
}

impl PairingProof {
    pub fn prepare(origin: &str) -> (Self, String) {
        let token = URL_SAFE_NO_PAD.encode(hex::decode(secret()).unwrap());
        let proof = Self {
            origin: origin.to_owned(),
            digest: Sha256::digest(token.as_bytes()).into(),
        };
        (proof, format!("{origin}/#pair={token}"))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum AuthDevicesCommand {
    List,
    Usage {
        id: String,
    },
    Save {
        policy: IpAccessPolicy,
    },
    Unblock {
        ip: IpAddr,
    },
    Revoke {
        id: String,
    },
    Block {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    #[serde(rename = "approve-device")]
    ApproveDevice {
        id: String,
        code: String,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Session {
    pub csrf: String,
    expires_at: u64,
    pub ip: IpAddr,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_seen: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub trusted_device: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_key: Option<String>,
    #[serde(default)]
    routes: RouteBindingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_info: Option<DeviceInfo>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Grant {
    digest: Option<[u8; 32]>,
    origin: String,
    expires_at: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Book {
    #[serde(skip)]
    pending: Vec<device::Pending>,
    sessions: HashMap<String, Session>,
    grants: HashMap<Uuid, Grant>,
    failures: HashMap<IpAddr, Vec<u64>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pair_failures: HashMap<IpAddr, Vec<u64>>,
    #[serde(default, deserialize_with = "deserialize_auto_blocks")]
    auto_blocks: HashMap<IpAddr, AutoBlock>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AutoBlock {
    #[serde(default)]
    id: Uuid,
    blocked_at: u64,
    attempts: u32,
}
pub(crate) struct BlockNotice {
    pub id: Uuid,
    pub ip: IpAddr,
    pub attempts: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacyAutoBlock {
    ip: IpAddr,
    blocked_at: u64,
    attempts: u32,
}

fn deserialize_auto_blocks<'de, D>(deserializer: D) -> Result<HashMap<IpAddr, AutoBlock>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    match value {
        Value::Object(entries) => entries
            .into_iter()
            .map(|(ip, value)| {
                let ip = ip.parse::<IpAddr>().map_err(D::Error::custom)?;
                let block = serde_json::from_value::<AutoBlock>(value).map_err(D::Error::custom)?;
                Ok((ip, block))
            })
            .collect(),
        Value::Array(entries) => {
            let mut blocks = HashMap::with_capacity(entries.len());
            for value in entries {
                let legacy =
                    serde_json::from_value::<LegacyAutoBlock>(value).map_err(D::Error::custom)?;
                if blocks
                    .insert(
                        legacy.ip,
                        AutoBlock {
                            id: Uuid::nil(),
                            blocked_at: legacy.blocked_at,
                            attempts: legacy.attempts,
                        },
                    )
                    .is_some()
                {
                    return Err(D::Error::custom("重复的自动封禁地址"));
                }
            }
            Ok(blocks)
        }
        _ => Err(D::Error::custom("自动封禁状态格式无效")),
    }
}

impl Book {
    fn prune(&mut self) -> bool {
        let before = (self.sessions.len(), self.grants.len());
        let now = unix_seconds();
        self.sessions.retain(|_, session| session.valid_at(now));
        self.pending.retain(|entry| entry.current(&self.sessions));
        self.grants.retain(|_, grant| grant.expires_at > now);
        let mut changed = before != (self.sessions.len(), self.grants.len());
        for (failures, window) in [
            (&mut self.failures, 300),
            (&mut self.pair_failures, PAIRING_TTL_SECS),
        ] {
            failures.retain(|_, attempts| {
                let count = attempts.len();
                attempts.retain(|at| now.saturating_sub(*at) < window);
                changed |= count != attempts.len() || attempts.is_empty();
                !attempts.is_empty()
            });
        }
        changed
    }

    fn claim_pair(
        &mut self,
        token: &str,
        origin: &str,
        address: IpAddr,
    ) -> Result<bool, LoginFailure> {
        if token.len() != PAIRING_TOKEN_LEN {
            return Err(LoginFailure::Denied);
        }
        if self
            .pair_failures
            .get(&address)
            .is_some_and(|attempts| attempts.len() >= PAIRING_MAX_FAILURES)
        {
            return Err(LoginFailure::PairLimited);
        }
        let digest = Sha256::digest(token.as_bytes());
        for grant in self.grants.values_mut() {
            if grant.origin == origin
                && grant
                    .digest
                    .as_ref()
                    .is_some_and(|stored| bool::from(stored.ct_eq(&digest[..])))
            {
                grant.digest = None;
                self.pair_failures.remove(&address);
                self.failures.remove(&address);
                return Ok(true);
            }
        }
        if self.pair_failures.len() >= MAX_FAILURE_ADDRESSES
            && !self.pair_failures.contains_key(&address)
        {
            return Err(LoginFailure::PairLimited);
        }
        self.pair_failures
            .entry(address)
            .or_default()
            .push(unix_seconds());
        Ok(false)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedAuthState {
    version: u16,
    identity_digest: String,
    cookie_suffix: String,
    #[serde(default)]
    policy: IpAccessPolicy,
    book: Book,
}
/// The caller stops its gateway before changing the persisted login identity.
pub fn save_gateway_password(
    directory: &bridge_storage::Directory,
    profile: &Profile,
    revoke_bound: bool,
) -> anyhow::Result<()> {
    let previous = directory
        .configured()
        .then(|| directory.read())
        .transpose()?;
    let expected = previous.as_ref().map(serde_json::to_vec).transpose()?;
    let store = AuthStateStore::open(directory)?;
    let payload = store
        .load()?
        .map(|bytes| -> anyhow::Result<Vec<u8>> {
            let mut state: PersistedAuthState = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(state.version == 1, "不支持的认证状态版本");
            let matches = previous
                .as_ref()
                .is_some_and(|previous| previous.auth_identity_digest() == state.identity_digest);
            state
                .book
                .sessions
                .retain(|_, session| matches && !revoke_bound && session.trusted_device);
            state.book.grants.clear();
            state.book.pending.clear();
            state.book.failures.clear();
            state.book.pair_failures.clear();
            state.identity_digest = profile.auth_identity_digest();
            Ok(serde_json::to_vec(&state)?)
        })
        .transpose()?;
    directory.save_checked_then(
        profile,
        || {
            let current = directory
                .configured()
                .then(|| directory.read())
                .transpose()?;
            anyhow::ensure!(
                current.as_ref().map(serde_json::to_vec).transpose()? == expected,
                "登录设置已变化"
            );
            Ok(())
        },
        || {
            if let Some(payload) = &payload {
                store.save(payload)?;
            }
            Ok(())
        },
    )
}

#[derive(Clone, Copy, Debug)]
pub struct RequestClient {
    pub address: IpAddr,
}

pub struct Auth {
    pub(crate) lan: Option<crate::lan::PublicIdentity>,
    proofs: device::Proofs,
    book: Mutex<Book>,
    access_changed: watch::Sender<()>,
    login_slot: Arc<Semaphore>,
    store: Option<AuthStateStore>,
    transfer_usage: Option<Arc<TransferUsageStore>>,
    identity_digest: String,
    cookie_suffix: String,
    policy: Mutex<IpAccessPolicy>,
    pub cookie: String,
}

impl Auth {
    #[cfg(test)]
    pub fn new(id: Uuid) -> Self {
        let cookie_suffix = id.simple().to_string();
        Self {
            book: Mutex::new(Book::default()),
            lan: None,
            proofs: device::Proofs::default(),
            access_changed: watch::channel(()).0,
            login_slot: Arc::new(Semaphore::new(1)),
            store: None,
            transfer_usage: None,
            identity_digest: String::new(),
            cookie: format!("codex_mobile_session_{}", &cookie_suffix[..24]),
            cookie_suffix,
            policy: Mutex::new(IpAccessPolicy::default()),
        }
    }

    pub fn open(profile: &Profile, store: AuthStateStore) -> anyhow::Result<Self> {
        let identity_digest = profile.auth_identity_digest();
        let (mut state, mut changed) = match store.load()? {
            Some(bytes) => {
                let value: Value = serde_json::from_slice(&bytes).context("认证状态格式无效")?;
                let legacy_auto_blocks = value
                    .get("book")
                    .and_then(Value::as_object)
                    .and_then(|book| book.get("autoBlocks"))
                    .is_some_and(Value::is_array);
                let state: PersistedAuthState =
                    serde_json::from_value(value).context("认证状态格式无效")?;
                anyhow::ensure!(state.version == 1, "不支持的认证状态版本");
                (state, legacy_auto_blocks)
            }
            None => (
                PersistedAuthState {
                    version: 1,
                    identity_digest: identity_digest.clone(),
                    cookie_suffix: secret(),
                    policy: profile.access_policy.clone(),
                    book: Book::default(),
                },
                true,
            ),
        };
        if state.cookie_suffix.is_empty() {
            state.cookie_suffix = secret();
            changed = true;
        }
        if state.identity_digest != identity_digest {
            state.identity_digest = identity_digest.clone();
            state.book.sessions.clear();
            state.book.grants.clear();
            state.book.failures.clear();
            state.book.pair_failures.clear();
            state.book.auto_blocks.clear();
            changed = true;
        }
        let mut block_ids = std::collections::HashSet::new();
        for block in state.book.auto_blocks.values_mut() {
            if block.id.is_nil() {
                block.id = Uuid::new_v4();
                changed = true;
            }
            anyhow::ensure!(block_ids.insert(block.id), "自动封禁事件标识重复");
        }
        state.policy = state
            .policy
            .clone()
            .normalize()
            .context("认证 IP 访问规则无效")?;
        anyhow::ensure!(
            valid_hex(&state.identity_digest, 64) && valid_hex(&state.cookie_suffix, 64),
            "认证状态身份格式无效"
        );
        anyhow::ensure!(
            state.book.sessions.len() <= 64
                && state.book.grants.len() <= 16
                && state.book.failures.len() <= MAX_FAILURE_ADDRESSES
                && state.book.pair_failures.len() <= MAX_FAILURE_ADDRESSES
                && state
                    .book
                    .pair_failures
                    .values()
                    .all(|attempts| attempts.len() <= PAIRING_MAX_FAILURES)
                && state.book.auto_blocks.len() <= 256,
            "认证状态超出安全上限"
        );
        anyhow::ensure!(
            state
                .book
                .sessions
                .iter()
                .all(|(key, session)| { valid_hex(key, 64) && valid_hex(&session.csrf, 64) }),
            "认证会话状态格式无效"
        );
        let auth = Self {
            book: Mutex::new(state.book),
            lan: None,
            proofs: device::Proofs::default(),
            access_changed: watch::channel(()).0,
            login_slot: Arc::new(Semaphore::new(1)),
            store: Some(store),
            transfer_usage: None,
            identity_digest,
            cookie: format!("codex_mobile_session_{}", &state.cookie_suffix[..24]),
            cookie_suffix: state.cookie_suffix,
            policy: Mutex::new(state.policy),
        };
        if changed {
            let book = auth
                .book
                .lock()
                .map_err(|_| anyhow::anyhow!("认证状态锁已损坏"))?;
            auth.persist(&book)?;
        }
        Ok(auth)
    }

    pub(crate) fn gateway_id(&self) -> String {
        gateway_display_id(&self.cookie)
    }

    pub fn with_transfer_usage(mut self, transfer_usage: Arc<TransferUsageStore>) -> Self {
        self.transfer_usage = Some(transfer_usage);
        self
    }

    fn persist(&self, book: &Book) -> anyhow::Result<()> {
        if let Some(store) = &self.store {
            let mut saved = book.clone();
            saved.sessions.retain(|_, session| {
                !matches!(session.source.as_str(), "cloud-web" | "cloud-mobile")
            });
            let state = PersistedAuthState {
                version: 1,
                identity_digest: self.identity_digest.clone(),
                cookie_suffix: self.cookie_suffix.clone(),
                policy: self
                    .policy
                    .lock()
                    .map_err(|_| anyhow::anyhow!("认证规则锁已损坏"))?
                    .clone(),
                book: saved,
            };
            store.save(&serde_json::to_vec(&state)?)?;
        }
        Ok(())
    }

    pub fn login_status_for(&self, address: IpAddr) -> Value {
        let mut book = self.book.lock().unwrap();
        if book.prune() {
            let _ = self.persist(&book);
        }
        let attempts = book.failures.get(&address).map_or(0, Vec::len);
        let blocked = !self.permitted_locked(&book, address);
        let remaining = 5usize.saturating_sub(attempts);
        json!({"attemptsRemaining":if blocked { 0 } else { remaining },"attemptLimit":5,"blocked":blocked})
    }

    pub fn permitted(&self, address: IpAddr) -> bool {
        let book = self.book.lock().unwrap();
        self.permitted_locked(&book, address)
    }
    /// The book lock is held until a mutation is persisted or rolled back.
    /// Project only committed block events, never session or pairing secrets.
    pub(crate) fn notification_blocks(&self) -> Result<Vec<BlockNotice>, String> {
        let book = self.book.lock().map_err(|_| "自动封禁状态暂不可用")?;
        Ok(book
            .auto_blocks
            .iter()
            .map(|(ip, block)| BlockNotice {
                id: block.id,
                ip: *ip,
                attempts: block.attempts,
            })
            .collect())
    }

    fn permitted_locked(&self, book: &Book, address: IpAddr) -> bool {
        if book.auto_blocks.contains_key(&address) {
            return false;
        }
        self.policy
            .lock()
            .map(|policy| policy.permits(address))
            .unwrap_or(false)
    }

    pub async fn password(
        &self,
        profile: Profile,
        username: String,
        password: String,
        address: IpAddr,
    ) -> Result<bool, String> {
        let Ok(permit) = self.login_slot.clone().try_acquire_owned() else {
            return Ok(false);
        };
        if !self.permitted(address) || username.len() > 200 || password.len() > 4000 {
            return Ok(false);
        }
        let verified = tokio::task::spawn_blocking(move || {
            let valid = profile.verify(&username, &password);
            (permit, valid)
        })
        .await;
        let Ok((_permit, valid)) = verified else {
            return Ok(false);
        };
        let mut book = self.book.lock().unwrap();
        let previous = book.clone();
        book.prune();
        if valid {
            book.failures.remove(&address);
        } else {
            let attempt_count = {
                let attempts = book.failures.entry(address).or_default();
                attempts.push(unix_seconds());
                attempts.len()
            };
            if attempt_count >= 5 {
                book.auto_blocks.insert(
                    address,
                    AutoBlock {
                        id: Uuid::new_v4(),
                        blocked_at: unix_seconds(),
                        attempts: attempt_count as u32,
                    },
                );
                book.sessions.retain(|_, session| session.ip != address);
            }
        }
        if let Err(error) = self.persist(&book) {
            *book = previous;
            return Err(error.to_string());
        }
        if book.auto_blocks.contains_key(&address) {
            self.access_changed.send_replace(());
        }
        Ok(valid)
    }

    pub(crate) fn register_pairing(&self, proof: PairingProof) -> Result<Value, String> {
        let address = proof.origin.strip_prefix("https://").and_then(|host| {
            host.parse::<std::net::SocketAddrV4>().ok().or_else(|| {
                host.parse()
                    .ok()
                    .map(|ip| std::net::SocketAddrV4::new(ip, 443))
            })
        });
        if !address.is_some_and(|socket| {
            socket.ip().is_private()
                && socket.port() != 0
                && crate::lan::origin(socket.into()) == proof.origin
        }) {
            return Err("手机无法使用本机回环地址，请先配置局域网入口".into());
        }
        let mut book = self.book.lock().unwrap();
        let mut next = book.clone();
        next.prune();
        next.grants.retain(|_, grant| grant.origin != proof.origin);
        if next.grants.len() >= 16 {
            return Err("配对请求过多".into());
        }
        let id = Uuid::new_v4();
        let expires = unix_seconds().saturating_add(PAIRING_TTL_SECS);
        next.grants.insert(
            id,
            Grant {
                origin: proof.origin,
                digest: Some(proof.digest),
                expires_at: expires,
            },
        );
        self.persist(&next).map_err(|error| error.to_string())?;
        *book = next;
        Ok(json!({"id":id,"expires":expires,"state":"active"}))
    }

    pub fn grant(&self, command: Pairing, origin: &str) -> Result<Value, String> {
        if let Pairing::Create { url } = &command {
            if url.trim_end_matches('/') != origin {
                return Err("无效的配对请求".into());
            }
            let (proof, link) = PairingProof::prepare(origin);
            let mut value = self.register_pairing(proof)?;
            value["url"] = json!(link);
            return Ok(value);
        }
        let mut book = self.book.lock().unwrap();
        let previous = book.clone();
        let changed = book.prune();
        let result = match command {
            Pairing::Revoke { id } => {
                let state = match book.grants.get(&id) {
                    Some(grant) if grant.digest.is_none() => "used",
                    Some(_) => {
                        book.grants.remove(&id);
                        "revoked"
                    }
                    None => "expired",
                };
                Ok(json!({"state":state}))
            }
            Pairing::Status { ids } if ids.len() <= 32 => {
                let mut states = json!({});
                for id in ids {
                    states[id.to_string()] = json!(match book.grants.get(&id) {
                        Some(grant) if grant.digest.is_some() => "active",
                        Some(_) => "used",
                        None => "expired",
                    });
                }
                let value = json!({"states":states});
                if !changed {
                    return Ok(value);
                }
                Ok(value)
            }
            _ => Err("无效的配对请求".into()),
        };
        match result {
            Ok(value) => {
                if let Err(error) = self.persist(&book) {
                    *book = previous;
                    Err(error.to_string())
                } else {
                    Ok(value)
                }
            }
            Err(error) => {
                *book = previous;
                Err(error)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn create(
        &self,
        headers: &HeaderMap,
        hours: u16,
        address: IpAddr,
        proof: LoginProof<'_>,
    ) -> Result<(String, String), LoginFailure> {
        self.create_bound(headers, hours, address, proof, None)
    }

    pub(crate) fn create_bound(
        &self,
        headers: &HeaderMap,
        hours: u16,
        address: IpAddr,
        proof: LoginProof<'_>,
        device_key: Option<String>,
    ) -> Result<(String, String), LoginFailure> {
        let mut book = self.book.lock().unwrap();
        if !self.permitted_locked(&book, address) {
            return Err(LoginFailure::Denied);
        }
        // A grant, the replaced cookie and the new login share one commit.
        let mut next = book.clone();
        next.prune();
        if let LoginProof::Pair { token, origin } = proof
            && !next.claim_pair(token, origin, address)?
        {
            self.persist(&next).map_err(|_| LoginFailure::Storage)?;
            *book = next;
            return Err(LoginFailure::Denied);
        }
        if let Some(previous) = self.token(headers)
            && let Some((owner, _)) = self.resolve_token(&next, headers, previous)
        {
            let owner = owner.to_owned();
            next.sessions.remove(&owner);
        }
        if next.sessions.len() >= 64 {
            return Err(LoginFailure::Full);
        }
        let trusted_device = device_key.is_some()
            && user_agent(headers).is_some_and(bridge_storage::device_info::is_mobile_client);
        let token = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        let csrf = secret();
        let expires_at = if trusted_device || hours == 0 {
            0
        } else {
            unix_seconds().saturating_add(u64::from(hours) * 3600)
        };
        let (source, expires_at) = match proof {
            LoginProof::CloudWeb { expires } | LoginProof::CloudMobile { expires } => {
                if device_key.is_some() || !address.is_loopback() || expires <= unix_seconds() {
                    return Err(LoginFailure::Denied);
                }
                (
                    if matches!(proof, LoginProof::CloudMobile { .. }) {
                        "cloud-mobile"
                    } else {
                        "cloud-web"
                    },
                    if expires_at == 0 {
                        expires
                    } else {
                        expires.min(expires_at)
                    },
                )
            }
            _ => ("direct", expires_at),
        };
        next.sessions.insert(
            token_key(&token),
            Session {
                csrf: csrf.clone(),
                expires_at,
                ip: address,
                created_at: unix_seconds(),
                last_seen: unix_seconds(),
                name: String::new(),
                source: source.into(),
                trusted_device,
                device_key,
                routes: RouteBindingState::default(),
                client_info: user_agent(headers).map(describe_device),
            },
        );
        self.persist(&next).map_err(|_| LoginFailure::Storage)?;
        *book = next;
        self.access_changed.send_replace(());
        let mut cookie = self.header(&token);
        if trusted_device {
            cookie.push_str("; Max-Age=34560000");
        }
        Ok((cookie, csrf))
    }

    pub fn header(&self, token: &str) -> String {
        format!(
            "{}={token}; Path=/; HttpOnly; SameSite=Strict{}",
            self.cookie,
            if token.is_empty() { "; Max-Age=0" } else { "" }
        )
    }

    fn cookie_value<'header>(headers: &'header HeaderMap, cookie: &str) -> Option<&'header str> {
        headers
            .get("cookie")?
            .to_str()
            .ok()?
            .split(';')
            .filter_map(|pair| pair.trim().split_once('='))
            .find_map(|(name, value)| (name == cookie).then_some(value))
    }

    fn token<'header>(&self, headers: &'header HeaderMap) -> Option<&'header str> {
        Self::cookie_value(headers, &self.cookie)
            .or_else(|| {
                Self::cookie_value(headers, &format!("codex_bridge_{}", self.cookie_suffix))
            })
            .or_else(|| Self::cookie_value(headers, "codex_mobile_session"))
    }

    // Only migrate an authenticated preview session from this same profile.
    pub(crate) fn migrate_cookie(&self, headers: &HeaderMap, response: &mut HeaderMap) {
        use axum::http::header::SET_COOKIE;
        let legacy_preview = format!("codex_bridge_{}", self.cookie_suffix);
        for legacy in [&*legacy_preview, "codex_mobile_session"] {
            let Some(value) = Self::cookie_value(headers, legacy) else {
                continue;
            };
            if Self::cookie_value(headers, &self.cookie).is_none()
                && (valid_hex(value, 64) || device::valid_token(value))
            {
                response.append(SET_COOKIE, self.header(value).parse().unwrap());
            }
            let clear = format!("{legacy}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0");
            response.append(SET_COOKIE, clear.parse().unwrap());
            break;
        }
    }

    pub(crate) async fn access_revoked(&self, headers: &HeaderMap, client: RequestClient) {
        let mut changes = self.access_changed.subscribe();
        while self.permitted(client.address) && self.session(headers).is_some() {
            tokio::select! {
                _ = changes.changed() => {},
                _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {},
            }
        }
    }

    pub fn session(&self, headers: &HeaderMap) -> Option<Session> {
        self.session_identity(headers).map(|(_, session)| session)
    }

    pub fn session_owner(&self, headers: &HeaderMap) -> Option<String> {
        self.session_identity(headers).map(|(owner, _)| owner)
    }

    pub(crate) fn active_owner(&self, owner: &str) -> bool {
        let book = self.book.lock().unwrap();
        book.sessions.get(owner).is_some_and(|session| {
            session.valid_at(unix_seconds()) && self.permitted_locked(&book, session.ip)
        })
    }

    pub fn session_identity(&self, headers: &HeaderMap) -> Option<(String, Session)> {
        let token = self.token(headers)?;
        let mut book = self.book.lock().unwrap();
        if book.prune() {
            let _ = self.persist(&book);
        }
        let (key, session) = self.resolve_token(&book, headers, token)?;
        if !self.permitted_locked(&book, session.ip) {
            return None;
        }
        let key = key.to_owned();
        let now = unix_seconds();
        let mut changed = false;
        if let Some(session) = book.sessions.get_mut(&key) {
            if now.saturating_sub(session.last_seen) >= 60 {
                session.last_seen = now;
                changed = true;
            }
            if let Some(agent) = user_agent(headers) {
                let info = refresh_device(session.client_info.as_ref(), agent);
                if session.client_info.as_ref() != Some(&info) {
                    session.client_info = Some(info);
                    changed = true;
                }
            }
        }
        if changed {
            let _ = self.persist(&book);
        }
        book.sessions
            .get(&key)
            .cloned()
            .map(|session| (key, session))
    }

    pub fn transfer_summary(&self, headers: &HeaderMap) -> Result<Value, String> {
        let owner = self
            .session_owner(headers)
            .ok_or_else(|| "请登录".to_owned())?;
        self.transfer_usage
            .as_ref()
            .ok_or_else(|| "传输用量暂不可用".to_owned())?
            .summary(&owner)
            .map_err(|error| error.to_string())
    }

    pub fn record_transfer(&self, record: &TransferUsageRecord) -> Result<(), String> {
        let book = self.book.lock().unwrap();
        let Some(session) = book.sessions.get(&record.owner) else {
            return Ok(());
        };
        if !session.valid_at(unix_seconds()) || !self.permitted_locked(&book, session.ip) {
            return Ok(());
        }
        self.transfer_usage
            .as_ref()
            .ok_or_else(|| "传输用量暂不可用".to_owned())?
            .record(record)
            .map_err(|error| error.to_string())
    }

    pub fn manage(&self, command: AuthDevicesCommand) -> Result<Value, String> {
        if let AuthDevicesCommand::Usage { id } = &command {
            ensure_id(id)?;
            let book = self.book.lock().unwrap();
            let Some(session) = book.sessions.get(id) else {
                return Err("登录设备已失效".into());
            };
            if !session.valid_at(unix_seconds()) || !self.permitted_locked(&book, session.ip) {
                return Err("登录设备已失效".into());
            }
            return self
                .transfer_usage
                .as_ref()
                .ok_or_else(|| "传输用量暂不可用".to_owned())?
                .summary(id)
                .map_err(|error| error.to_string());
        }
        let mut book = self.book.lock().unwrap();
        let previous_book = book.clone();
        let pruned = book.prune();
        if let AuthDevicesCommand::Block { id }
        | AuthDevicesCommand::Revoke { id }
        | AuthDevicesCommand::Rename { id, .. } = &command
            && !book.sessions.contains_key(id)
        {
            return Err("登录设备已失效".into());
        }
        let mut policy = self
            .policy
            .lock()
            .map_err(|_| "认证规则锁已损坏".to_owned())?;
        let previous_policy = policy.clone();
        let mut discarded_usage = Vec::new();
        let result = match command {
            AuthDevicesCommand::List if !pruned => return Ok(snapshot(&book, &policy)),
            AuthDevicesCommand::List => Ok(snapshot(&book, &policy)),
            AuthDevicesCommand::Usage { .. } => Err("无效的设备管理操作".into()),
            AuthDevicesCommand::ApproveDevice { id, code } => {
                book.approve_device(&id, &code)?;
                Ok(snapshot(&book, &policy))
            }
            AuthDevicesCommand::Save { policy: next } => {
                *policy = next.normalize().map_err(|error| error.to_string())?;
                let allowed = policy.clone();
                book.sessions
                    .retain(|_, session| allowed.permits(session.ip));
                Ok(snapshot(&book, &policy))
            }
            AuthDevicesCommand::Unblock { ip } => {
                let ip = bridge_domain::normalize_ip(ip);
                book.auto_blocks.remove(&ip);
                book.failures.remove(&ip);
                book.pair_failures.remove(&ip);
                policy.blocklist.retain(|candidate| *candidate != ip);
                Ok(snapshot(&book, &policy))
            }
            AuthDevicesCommand::Revoke { id } => {
                ensure_id(&id)?;
                if book.sessions.remove(&id).is_some() {
                    discarded_usage.push(id);
                }
                Ok(snapshot(&book, &policy))
            }
            AuthDevicesCommand::Block { id } => {
                ensure_id(&id)?;
                let ip = book
                    .sessions
                    .get(&id)
                    .map(|session| session.ip)
                    .ok_or_else(|| "登录设备已失效".to_owned())?;
                let mut next = policy.clone();
                next.blocklist.push(ip);
                *policy = next.normalize().map_err(|error| error.to_string())?;
                book.sessions.retain(|owner, session| {
                    if session.ip == ip {
                        discarded_usage.push(owner.clone());
                        false
                    } else {
                        true
                    }
                });
                Ok(snapshot(&book, &policy))
            }
            AuthDevicesCommand::Rename { id, name } => {
                ensure_id(&id)?;
                let name = validate_device_name(&name).map_err(|error| error.to_string())?;
                let session = book
                    .sessions
                    .get_mut(&id)
                    .ok_or_else(|| "登录设备已失效".to_owned())?;
                session.name = name;
                Ok(snapshot(&book, &policy))
            }
        };
        match result {
            Ok(value) => {
                let access_changed = previous_book.sessions.len() != book.sessions.len()
                    || previous_policy != *policy;
                drop(policy);
                if let Err(error) = self.persist(&book) {
                    *book = previous_book;
                    if let Ok(mut current) = self.policy.lock() {
                        *current = previous_policy;
                    }
                    Err(error.to_string())
                } else {
                    if access_changed {
                        self.access_changed.send_replace(());
                    }
                    if let Some(usage) = &self.transfer_usage {
                        for owner in &discarded_usage {
                            if let Err(error) = usage.discard(owner) {
                                eprintln!("无法清理已撤销登录的传输统计：{error:#}");
                            }
                        }
                    }
                    Ok(value)
                }
            }
            Err(error) => {
                *book = previous_book;
                *policy = previous_policy;
                Err(error)
            }
        }
    }

    pub fn logout(&self, headers: &HeaderMap) -> Result<(), String> {
        if let Some(token) = self.token(headers) {
            let mut book = self.book.lock().unwrap();
            let previous = book.clone();
            let Some((owner, _)) = self.resolve_token(&book, headers, token) else {
                return Ok(());
            };
            let owner = owner.to_owned();
            if let Some(ended) = book.sessions.remove(&owner) {
                if !matches!(ended.source.as_str(), "cloud-web" | "cloud-mobile")
                    && let Err(error) = self.persist(&book)
                {
                    *book = previous;
                    return Err(error.to_string());
                }
                self.access_changed.send_replace(());
                if let Some(usage) = &self.transfer_usage
                    && let Err(error) = usage.discard(&owner)
                {
                    eprintln!("无法清理已登出登录的传输统计：{error:#}");
                }
            }
        }
        Ok(())
    }
}

fn user_agent(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::USER_AGENT)?
        .to_str()
        .ok()
        .filter(|value| !value.is_empty())
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn valid_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn token_key(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn ensure_id(id: &str) -> Result<(), String> {
    if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("登录设备标识无效".into())
    }
}

fn snapshot(book: &Book, policy: &IpAccessPolicy) -> Value {
    let mut auto_blocks: Vec<Value> = book
        .auto_blocks
        .iter()
        .map(|(ip, block)| {
            json!({
                "ip": ip,
                "blockedAt": block.blocked_at,
                "attempts": block.attempts,
            })
        })
        .collect();
    auto_blocks.sort_by(|left, right| right["blockedAt"].as_u64().cmp(&left["blockedAt"].as_u64()));
    let mut sessions: Vec<Value> = book
        .sessions
        .iter()
        .map(|(id, session)| {
            json!({
                "id": id,
                "ip": session.ip,
                "name": session.name,
                "source": session.source,
                "trustedDevice": session.trusted_device,
                "confirmationPending": book.pending.iter().any(|item| item.owner == *id && item.current(&book.sessions)),
                "created": session.created_at,
                "lastSeen": session.last_seen,
                "expires": session.expires_at,
                "clientInfo": session.client_info.as_ref().map_or_else(|| json!({}), |info| json!(info)),
            })
        })
        .collect();
    sessions.sort_by(|left, right| right["lastSeen"].as_u64().cmp(&left["lastSeen"].as_u64()));
    json!({
        "policy": policy,
        "autoBlocks": auto_blocks,
        "sessions": sessions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;
    use bridge_storage::Directory;

    fn pair(
        auth: &Auth,
        token: &str,
        origin: &str,
        address: IpAddr,
    ) -> Result<(String, String), LoginFailure> {
        auth.create(
            &HeaderMap::new(),
            12,
            address,
            LoginProof::Pair { token, origin },
        )
    }

    #[test]
    fn pairing_is_single_use_and_scoped_to_an_enabled_lan_origin() {
        let auth = Auth::new(Uuid::new_v4());
        let origin = "https://192.168.10.12:8787";
        let create = || {
            auth.grant(Pairing::Create { url: origin.into() }, origin)
                .unwrap()["url"]
                .as_str()
                .unwrap()
                .split_once("#pair=")
                .unwrap()
                .1
                .to_owned()
        };
        let old = create();
        let current = create();
        assert_eq!(current.len(), 43);
        let address = "192.168.10.15".parse().unwrap();
        assert_eq!(
            pair(&auth, &old, origin, address).unwrap_err(),
            LoginFailure::Denied
        );
        assert_eq!(
            pair(&auth, &current, "https://192.168.10.13:8787", address).unwrap_err(),
            LoginFailure::Denied
        );
        assert!(pair(&auth, &current, origin, address).is_ok());
        assert!(auth.book.lock().unwrap().pair_failures.is_empty());
        assert_eq!(
            pair(&auth, &current, origin, address).unwrap_err(),
            LoginFailure::Denied
        );
    }

    #[test]
    fn pair_is_not_spent_on_denied_address_full_book_or_expired_grant() {
        let auth = Auth::new(Uuid::new_v4());
        let origin = "https://192.168.10.12:8787";
        let address = "192.168.10.15".parse().unwrap();
        let (proof, link) = PairingProof::prepare(origin);
        let token = link.split_once("#pair=").unwrap().1;
        let id: Uuid =
            serde_json::from_value(auth.register_pairing(proof).unwrap()["id"].clone()).unwrap();
        auth.policy.lock().unwrap().blocklist.push(address);
        assert_eq!(
            pair(&auth, token, origin, address).unwrap_err(),
            LoginFailure::Denied
        );
        auth.policy.lock().unwrap().blocklist.clear();
        for _ in 0..64 {
            auth.create(&HeaderMap::new(), 12, address, LoginProof::VerifiedPassword)
                .unwrap();
        }
        assert_eq!(
            pair(&auth, token, origin, address).unwrap_err(),
            LoginFailure::Full
        );
        let mut book = auth.book.lock().unwrap();
        assert!(book.grants[&id].digest.is_some());
        book.sessions.clear();
        book.grants.get_mut(&id).unwrap().expires_at = unix_seconds();
        drop(book);
        assert_eq!(
            pair(&auth, token, origin, address).unwrap_err(),
            LoginFailure::Denied
        );
        assert!(auth.book.lock().unwrap().sessions.is_empty());
    }

    #[test]
    fn pair_attempts_expire_independently_of_password_and_other_addresses() {
        let auth = Auth::new(Uuid::new_v4());
        let origin = "https://192.168.10.12:8787";
        let address = "192.168.10.15".parse().unwrap();
        for _ in 0..PAIRING_MAX_FAILURES {
            assert_eq!(
                pair(&auth, &"x".repeat(PAIRING_TOKEN_LEN), origin, address).unwrap_err(),
                LoginFailure::Denied
            );
        }
        let (proof, link) = PairingProof::prepare(origin);
        auth.register_pairing(proof).unwrap();
        let token = link.split_once("#pair=").unwrap().1;
        assert_eq!(
            pair(&auth, token, origin, address).unwrap_err(),
            LoginFailure::PairLimited
        );
        assert_eq!(auth.login_status_for(address)["attemptsRemaining"], 5);
        assert!(pair(&auth, token, origin, "192.168.10.16".parse().unwrap()).is_ok());
        auth.book
            .lock()
            .unwrap()
            .pair_failures
            .get_mut(&address)
            .unwrap()
            .fill(unix_seconds() - PAIRING_TTL_SECS);
        let (proof, link) = PairingProof::prepare(origin);
        auth.register_pairing(proof).unwrap();
        assert!(pair(&auth, link.split_once("#pair=").unwrap().1, origin, address).is_ok());
    }

    #[tokio::test]
    async fn persisted_sessions_and_failures_survive_restart_without_storing_bearer_tokens()
    -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("data"))?;
        let profile = Profile::new(root.path().join("codex"), 8787, "a-long-test-password")?;
        let auth = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        assert!(
            !auth
                .password(
                    profile.clone(),
                    "admin".into(),
                    "incorrect-password".into(),
                    IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                )
                .await
                .map_err(anyhow::Error::msg)?
        );
        let (cookie, csrf) = auth
            .create(
                &HeaderMap::new(),
                profile.session_hours,
                IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                LoginProof::VerifiedPassword,
            )
            .unwrap();
        let cookie = cookie
            .split(';')
            .next()
            .context("session cookie is absent")?;
        let token = cookie
            .split_once('=')
            .context("session cookie is malformed")?
            .1;
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, header::HeaderValue::from_str(cookie)?);
        let persisted = AuthStateStore::open(&directory)?
            .load()?
            .context("auth state was not persisted")?;
        assert!(
            !persisted
                .windows(token.len())
                .any(|window| window == token.as_bytes())
        );

        let reopened = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        assert_eq!(reopened.cookie, auth.cookie);
        let suffix = reopened
            .cookie
            .strip_prefix("codex_mobile_session_")
            .unwrap();
        assert!(valid_hex(suffix, 24));
        let legacy_cookie = format!("codex_bridge_{}={token}", auth.cookie_suffix);
        let mut legacy = HeaderMap::new();
        legacy.insert(header::COOKIE, legacy_cookie.parse()?);
        assert_eq!(reopened.session(&legacy).unwrap().csrf, csrf);
        let mut migrated = HeaderMap::new();
        reopened.migrate_cookie(&legacy, &mut migrated);
        let mut cookies = migrated.get_all(header::SET_COOKIE).iter();
        assert_eq!(cookies.next().unwrap(), &reopened.header(token));
        assert!(cookies.next().unwrap().to_str()?.ends_with("Max-Age=0"));
        legacy.insert(
            header::COOKIE,
            format!("{legacy_cookie}; {}=invalid", reopened.cookie).parse()?,
        );
        assert!(reopened.session(&legacy).is_none());
        assert_eq!(
            reopened.login_status_for(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))["attemptsRemaining"],
            4
        );
        assert_eq!(
            reopened.session(&headers).context("session was lost")?.csrf,
            csrf
        );

        headers.insert(
            header::USER_AGENT,
            "BridgeMobile/2.2.3-Android BridgeBuild/81 BridgeModel/Pixel".parse()?,
        );
        let refreshed = reopened.session(&headers).context("session was lost")?;
        assert!(!refreshed.trusted_device);
        assert_eq!(refreshed.csrf, csrf);
        headers.insert(header::USER_AGENT, "BridgeMobile/0.1-Android".parse()?);
        let persisted = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        assert!(persisted.session(&headers).is_some());
        let rows = persisted
            .manage(AuthDevicesCommand::List)
            .map_err(anyhow::Error::msg)?;
        assert_eq!(rows["sessions"][0]["clientInfo"]["appVersion"], "2.2.3");
        assert_eq!(rows["sessions"][0]["clientInfo"]["model"], "Pixel");
        assert!(!rows.to_string().contains("BridgeMobile/"));

        let mut changed_profile = profile;
        changed_profile.set_password("a-different-test-password")?;
        let after_password_change =
            Auth::open(&changed_profile, AuthStateStore::open(&directory)?)?;
        assert!(after_password_change.session(&headers).is_none());
        Ok(())
    }

    #[test]
    fn legacy_auto_blocks_array_is_migrated_to_a_map_on_open() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("data"))?;
        let profile = Profile::new(root.path().join("codex"), 8787, "a-long-test-password")?;
        let store = AuthStateStore::open(&directory)?;
        store.save(&serde_json::to_vec(&json!({
            "version": 1,
            "identityDigest": profile.auth_identity_digest(),
            "cookieSuffix": "a".repeat(64),
            "policy": profile.access_policy.clone(),
            "book": {
                "sessions": {},
                "grants": {},
                "failures": {},
                "autoBlocks": [{
                    "ip": "192.0.2.10",
                    "blockedAt": 123,
                    "attempts": 5
                }]
            }
        }))?)?;

        let auth = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        assert!(!auth.permitted("192.0.2.10".parse()?));

        let migrated: Value = serde_json::from_slice(
            &AuthStateStore::open(&directory)?
                .load()?
                .context("migrated auth state is absent")?,
        )?;
        assert!(migrated["book"]["autoBlocks"].is_object());
        assert_eq!(migrated["book"]["autoBlocks"]["192.0.2.10"]["attempts"], 5);
        assert_eq!(
            migrated["book"]["autoBlocks"]["192.0.2.10"]["blockedAt"],
            123
        );
        let first = auth.notification_blocks().map_err(anyhow::Error::msg)?[0].id;
        assert!(!first.is_nil());
        let reopened = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        assert_eq!(
            reopened.notification_blocks().map_err(anyhow::Error::msg)?[0].id,
            first
        );
        // A version-1 object without event IDs is normalized once as well.
        let mut object = migrated;
        object["book"]["autoBlocks"]["192.0.2.10"]
            .as_object_mut()
            .unwrap()
            .remove("id");
        store.save(&serde_json::to_vec(&object)?)?;
        let from_object = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        let second = from_object
            .notification_blocks()
            .map_err(anyhow::Error::msg)?[0]
            .id;
        assert!(!second.is_nil());
        assert_ne!(second, first);
        let mut duplicate: Value = serde_json::from_slice(&store.load()?.unwrap())?;
        duplicate["book"]["autoBlocks"]["192.0.2.11"] =
            duplicate["book"]["autoBlocks"]["192.0.2.10"].clone();
        store.save(&serde_json::to_vec(&duplicate)?)?;
        assert!(Auth::open(&profile, AuthStateStore::open(&directory)?).is_err());
        Ok(())
    }

    #[test]
    fn legacy_auto_blocks_array_rejects_duplicate_addresses() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("data"))?;
        let profile = Profile::new(root.path().join("codex"), 8787, "a-long-test-password")?;
        let store = AuthStateStore::open(&directory)?;
        store.save(&serde_json::to_vec(&json!({
            "version": 1,
            "identityDigest": profile.auth_identity_digest(),
            "cookieSuffix": "b".repeat(64),
            "policy": profile.access_policy.clone(),
            "book": {
                "sessions": {},
                "grants": {},
                "failures": {},
                "autoBlocks": [
                    {"ip": "192.0.2.10", "blockedAt": 123, "attempts": 5},
                    {"ip": "192.0.2.10", "blockedAt": 456, "attempts": 6}
                ]
            }
        }))?)?;

        let error = match Auth::open(&profile, AuthStateStore::open(&directory)?) {
            Ok(_) => anyhow::bail!("duplicate legacy auto block was accepted"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("认证状态格式无效"));
        Ok(())
    }

    #[test]
    fn pairing_grants_survive_restart_and_remain_single_use() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("data"))?;
        let profile = Profile::new(root.path().join("codex"), 8787, "a-long-test-password")?;
        let auth = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        let origin = "https://192.168.10.12:8787";
        let value = auth
            .grant(Pairing::Create { url: origin.into() }, origin)
            .map_err(anyhow::Error::msg)?;
        let token = value["url"]
            .as_str()
            .context("pairing URL is absent")?
            .split_once("#pair=")
            .context("pairing token is absent")?
            .1
            .to_owned();

        let address = "192.168.10.15".parse()?;
        let db = rusqlite::Connection::open(directory.root().join("auth-state.sqlite3"))?;
        db.execute_batch("CREATE TRIGGER fail_login BEFORE UPDATE ON auth_state BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;
        assert_eq!(
            pair(&auth, &token, origin, address).unwrap_err(),
            LoginFailure::Storage
        );
        assert!(auth.book.lock().unwrap().sessions.is_empty());
        assert!(
            auth.book
                .lock()
                .unwrap()
                .grants
                .values()
                .all(|grant| grant.digest.is_some())
        );
        db.execute_batch("DROP TRIGGER fail_login")?;
        let reopened = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        let (cookie, csrf) = pair(&reopened, &token, origin, address).unwrap();
        let after = Auth::open(&profile, AuthStateStore::open(&directory)?)?;
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.split(';').next().unwrap().parse()?);
        assert_eq!(after.session(&headers).unwrap().csrf, csrf);
        assert_eq!(
            pair(&after, &token, origin, address).unwrap_err(),
            LoginFailure::Denied
        );
        Ok(())
    }

    #[test]
    fn device_management_returns_safe_rows_and_applies_revocation_and_policy() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("data"))?;
        let usage = Arc::new(TransferUsageStore::open(&directory)?);
        let auth = Auth::new(Uuid::new_v4()).with_transfer_usage(usage.clone());
        let address = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        let (cookie, _) = auth
            .create(&HeaderMap::new(), 12, address, LoginProof::VerifiedPassword)
            .unwrap();
        let revoked_id = token_key(
            cookie
                .split_once('=')
                .context("cookie is malformed")?
                .1
                .split(';')
                .next()
                .unwrap(),
        );
        let (blocked_cookie, _) = auth
            .create(&HeaderMap::new(), 12, address, LoginProof::VerifiedPassword)
            .unwrap();
        let blocked_id = token_key(
            blocked_cookie
                .split_once('=')
                .context("cookie is malformed")?
                .1
                .split(';')
                .next()
                .unwrap(),
        );
        for (owner, session_id) in [(&revoked_id, "revoked"), (&blocked_id, "blocked")] {
            usage.record(&TransferUsageRecord {
                owner: owner.clone(),
                provider: "codex".into(),
                host: "local".into(),
                session_id: session_id.into(),
                title: "fixture".into(),
                bytes: 7,
                method: "cli".into(),
                host_label: String::new(),
                reused_bytes: 0,
            })?;
        }
        let listed = auth
            .manage(AuthDevicesCommand::List)
            .map_err(anyhow::Error::msg)?;
        assert_eq!(listed["sessions"].as_array().unwrap().len(), 2);
        assert!(listed["sessions"][0].get("csrf").is_none());
        assert_eq!(
            auth.manage(AuthDevicesCommand::Usage {
                id: revoked_id.clone(),
            })
            .map_err(anyhow::Error::msg)?["totalBytes"],
            7
        );
        auth.manage(AuthDevicesCommand::Revoke {
            id: revoked_id.clone(),
        })
        .map_err(anyhow::Error::msg)?;
        assert_eq!(usage.summary(&revoked_id)?["sessions"], json!([]));
        let renamed = auth
            .manage(AuthDevicesCommand::Rename {
                id: blocked_id.clone(),
                name: "测试设备".into(),
            })
            .map_err(anyhow::Error::msg)?;
        assert_eq!(renamed["sessions"][0]["name"], "测试设备");
        let blocked = auth
            .manage(AuthDevicesCommand::Block {
                id: blocked_id.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        assert!(blocked["sessions"].as_array().unwrap().is_empty());
        assert!(!auth.permitted(address));
        assert_eq!(usage.summary(&blocked_id)?["sessions"], json!([]));
        let policy = IpAccessPolicy {
            allowlist_enabled: false,
            allowlist: Vec::new(),
            blocklist: Vec::new(),
            trusted_proxies: Vec::new(),
        };
        auth.manage(AuthDevicesCommand::Save { policy })
            .map_err(anyhow::Error::msg)?;
        assert!(auth.permitted(address));
        Ok(())
    }
}
