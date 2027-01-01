//! Read the desktop's existing account registry. Status reads never open a login session.
use crate::registration_file::{
    LegacyFileIdentity, directory_identity, read_registration_file, verify_directory,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::Url;
use uuid::Uuid;

mod management;
mod mobile;
mod session;
#[cfg(test)]
mod tests;
mod web;
pub use management::{AccountStore, Enrollment, Logout};
pub use mobile::{MobileBinding, mobile_permission};
pub use session::{ExpiryCheck, Session};
pub use session::{GatewayCredential, gateway_credential};
pub use web::{WebAccess, web_access};

pub fn exact_origin(value: &str) -> Result<Url> {
    ensure!(
        value.is_ascii() && value.len() <= 2048,
        "invalid cloud origin"
    );
    let url = Url::parse(value)?;
    ensure!(
        url.scheme() == "https"
            && url.port() != Some(0)
            && url.origin().ascii_serialization() == value,
        "expected an exact HTTPS origin"
    );
    Ok(url)
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Config {
    origin: String,
    account_id: String,
    gateway_id: String,
    login: String,
    enabled: bool,
}

impl Config {
    fn id(&self) -> Result<String> {
        exact_origin(&self.origin)?;
        for id in [&self.account_id, &self.gateway_id] {
            let uuid = Uuid::parse_str(id)?;
            ensure!(!uuid.is_nil() && uuid.to_string() == *id, "云账号身份无效");
        }
        ensure!(self.login.chars().count() <= 320 && !self.login.chars().any(char::is_control));
        let mut digest = Sha256::new();
        digest.update(&self.origin);
        digest.update([0]);
        digest.update(&self.account_id);
        Ok(hex::encode(digest.finalize()))
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Profile {
    config: Config,
    connection_enabled: bool,
    connection_generation: u64,
    #[serde(default, skip_serializing_if = "enrollment_complete")]
    enrollment_pending: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u8,
    generation: u64,
    profiles: BTreeMap<String, Profile>,
}

fn enrollment_complete(pending: &bool) -> bool {
    !pending
}
fn registry(root: &Path) -> Result<(Registry, bool)> {
    if let Some(bytes) = read_registration_file(&root.join("cloud-profiles.json"), 1024 * 1024)? {
        let data: Registry = serde_json::from_slice(&bytes)?;
        ensure!(data.version == 1 && data.generation < (1_u64 << 53) - 1);
        for (id, profile) in &data.profiles {
            ensure!(profile.config.id()? == *id);
            ensure!((1..=data.generation).contains(&profile.connection_generation));
        }
        return Ok((data, false));
    }
    // An empty, damaged or replaced registry must never resurrect a logged-out profile.
    let mut profiles = BTreeMap::new();
    if let Some(bytes) = read_registration_file(&root.join("cloud-account.json"), 8192)? {
        let value: Value = serde_json::from_slice(&bytes)?;
        if value != json!({}) {
            let config: Config = serde_json::from_slice(&bytes)?;
            profiles.insert(
                config.id()?,
                Profile {
                    config,
                    connection_enabled: true,
                    connection_generation: 1,
                    enrollment_pending: false,
                },
            );
        }
    }
    Ok((
        Registry {
            version: 1,
            generation: profiles.len() as u64,
            profiles,
        },
        true,
    ))
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Entitlement {
    pub required: bool,
    active: bool,
    expires_at: Option<String>,
    server_time: String,
}

impl Entitlement {
    fn server_time(&self) -> Result<OffsetDateTime> {
        Ok(OffsetDateTime::parse(&self.server_time, &Rfc3339)?)
    }

    pub fn checked(mut self, elapsed: f64) -> Result<Self> {
        let server = self.server_time()?;
        if let Some(expires) = &self.expires_at {
            let end = OffsetDateTime::parse(expires, &Rfc3339)?;
            if self.required && (end - server).as_seconds_f64() <= elapsed {
                self.active = false;
            }
        } else {
            ensure!(!self.required || !self.active, "缺少服务到期时间");
        }
        Ok(self)
    }
}

#[derive(Default)]
struct CachedEntitlement {
    value: Option<Entitlement>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Cached {
    scope: String,
    gateway_id: String,
    checked_at: f64,
    #[serde(default)]
    entitlement: Option<Entitlement>,
    #[serde(default)]
    code: String,
}

fn valid_cache_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 80
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn cached(
    root: &Path,
    id: &str,
    profile: &Profile,
    single: bool,
) -> Result<Option<CachedEntitlement>> {
    let parent = root.join("cloud-profiles");
    let path = parent.join(id);
    let mut bytes = None;
    if let Some(parent_id) = directory_identity(&parent)? {
        if let Some(dir_id) = directory_identity(&path)? {
            bytes = read_registration_file(&path.join("cloud-entitlement.json"), 8192)?;
            verify_directory(&path, dir_id)?;
        }
        verify_directory(&parent, parent_id)?;
    }
    if single && bytes.is_none() {
        bytes = read_registration_file(&root.join("cloud-entitlement.json"), 8192)?;
    }
    let Some(bytes) = bytes else { return Ok(None) };
    let item: Cached = serde_json::from_slice(&bytes)?;
    ensure!(item.scope == id && item.gateway_id == profile.config.gateway_id);
    let elapsed = (OffsetDateTime::now_utc().unix_timestamp() as f64 - item.checked_at).max(0.0);
    let error = if item.code.is_empty() {
        None
    } else if valid_cache_code(&item.code) {
        Some(item.code)
    } else {
        Some("invalid_entitlement_response".to_owned())
    };
    let value = item
        .entitlement
        .map(|entitlement| entitlement.checked(elapsed))
        .transpose()?;
    Ok(Some(CachedEntitlement { value, error }))
}

pub fn status(root: &Path) -> Result<Value> {
    let identity = directory_identity(root)?.context("找不到云账号资料目录")?;
    let (data, single) = registry(root)?;
    let mut profiles = Vec::new();
    for (id, profile) in data.profiles {
        let config = &profile.config;
        let cached = cached(root, &id, &profile, single).unwrap_or_default();
        let migration = session::migration_required(root, &id)?;
        let web = web::state(root, &id, &config.gateway_id);
        profiles.push(json!({
            "profile_id":id, "configured":true, "enabled":profile.connection_enabled,
            "origin":config.origin, "account_id":config.account_id, "gateway_id":config.gateway_id,
            "login":config.login, "connection_generation":profile.connection_generation,
            "runtime":if profile.enrollment_pending {json!({"state":"unavailable","code":"login_required"})}else{json!({"state":if profile.connection_enabled {"stopped"} else {"disabled"}})},
            "login_required":profile.enrollment_pending,
            "credentials_migration_required":migration,
            "entitlement":cached.as_ref().and_then(|value| value.value.as_ref()),
            "entitlement_error":cached.and_then(|value| value.error),
            "web_access":match web {
                Ok(state) => json!({"allowed":state.allowed,"revision":state.revision,"error":""}),
                Err(_) => json!({"allowed":false,"revision":0,"error":"web_access_storage_error"}),
            },
        }));
    }
    verify_directory(root, identity)?;
    Ok(json!({"profiles_generation":data.generation, "profiles":profiles}))
}
