use super::{
    Entitlement, LegacyFileIdentity, Profile, cached, directory_identity, registry,
    verify_directory,
};
use crate::registration_file::verify_directory_after_write;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::Arc,
};
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

#[cfg(windows)]
#[path = "windows.rs"]
mod native;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod native;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod native;

#[cfg(target_os = "macos")]
pub(super) use native::migration_required;
#[cfg(not(target_os = "macos"))]
pub(super) fn migration_required(_root: &Path, _id: &str) -> Result<bool> {
    Ok(false)
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) fn service(root: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let canonical = root.canonicalize()?;
    let name = canonical.to_str().context("云账号目录不是有效文本")?;
    #[cfg(windows)]
    let name = name.strip_prefix(r"\\?\").unwrap_or(name);
    let digest = hex::encode(Sha256::digest(name.as_bytes()));
    Ok(format!(
        "io.github.try2love.codexmobilebridge.{}.cloud.v1",
        &digest[..24]
    ))
}

// Match the existing account file lock, including the session lock suffix.
pub(super) fn account_lock(root: &Path) -> Result<File> {
    let path = root.join("cloud-account.lock.lock");
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    ensure!(file.metadata()?.is_file() && !file.metadata()?.file_type().is_symlink());
    file.try_lock().context("云账号正在更新，请稍后重试")?;
    Ok(file)
}

#[derive(Deserialize, Serialize)]
pub(super) struct Credential {
    pub origin: String,
    pub account_id: String,
    pub gateway_id: String,
    pub device_token: String,
    pub access_token: String,
    pub refresh_token: String,
    pub access_deadline: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_request_id: Option<Uuid>,
    #[serde(flatten)]
    pub other: std::collections::BTreeMap<String, Value>,
}

impl Drop for Credential {
    fn drop(&mut self) {
        self.device_token.zeroize();
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        for field in self.other.values_mut() {
            if let Value::String(secret) = field {
                secret.zeroize();
            }
        }
    }
}

// Keep the same profile and lock through vault access, the HTTP request and the cache write.
pub struct ExpiryCheck {
    root: PathBuf,
    identity: LegacyFileIdentity,
    id: String,
    profile: Profile,
    previous: Option<Entitlement>,
    _lock: File,
}

pub struct Session {
    check: Arc<ExpiryCheck>,
    credential: Credential,
    original: Zeroizing<String>,
}

pub(super) fn read_secret(root: &Path, id: &str) -> Result<Option<Zeroizing<String>>> {
    native::read_optional(root, id)
}
pub(super) fn write_secret(
    root: &Path,
    id: &str,
    previous: Option<&str>,
    next: &str,
) -> Result<()> {
    native::write(root, id, previous, next)
}
fn valid_token(token: &str) -> bool {
    (1..=4096).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
}
pub struct GatewayCredential {
    pub origin: String,
    pub account_id: Uuid,
    pub gateway_id: Uuid,
    pub device_token: Zeroizing<String>,
    pub control_private: Zeroizing<String>,
    pub preview_private: Zeroizing<String>,
}
pub fn gateway_credential(root: &Path, id: &str, generation: u64) -> Result<GatewayCredential> {
    let identity = directory_identity(root)?.context("云账号资料目录已变化")?;
    let _lock = account_lock(root)?;
    let (data, _) = registry(root)?;
    let profile = data.profiles.get(id).context("云账号已变化")?;
    ensure!(
        !profile.enrollment_pending
            && profile.connection_enabled
            && profile.config.enabled
            && profile.connection_generation == generation,
        "云账号连接已变化"
    );
    let raw = native::read(root, id)?;
    let mut credential: Credential = serde_json::from_str(&raw)?;
    ensure!(
        credential.origin == profile.config.origin
            && credential.account_id == profile.config.account_id
            && credential.gateway_id == profile.config.gateway_id
            && valid_token(&credential.device_token),
        "云设备身份不匹配"
    );
    verify_directory_after_write(root, identity)?;
    Ok(GatewayCredential {
        origin: credential.origin.clone(),
        account_id: Uuid::parse_str(&credential.account_id)?,
        gateway_id: Uuid::parse_str(&credential.gateway_id)?,
        device_token: Zeroizing::new(std::mem::take(&mut credential.device_token)),
        control_private: Zeroizing::new(
            credential
                .other
                .get("control_private")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        ),
        preview_private: Zeroizing::new(
            credential
                .other
                .get("preview_private")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        ),
    })
}

impl ExpiryCheck {
    pub fn open(root: PathBuf, id: String, generation: u64) -> Result<Arc<Self>> {
        let identity = directory_identity(&root)?.context("云账号资料目录已变化")?;
        let lock = account_lock(&root)?;
        let identity = verify_directory_after_write(&root, identity)?;
        let (mut data, single) = registry(&root)?;
        let profile = data.profiles.remove(&id).context("云账号已变化")?;
        ensure!(
            profile.connection_generation == generation,
            "云账号连接已变化"
        );
        let previous = cached(&root, &id, &profile, single)
            .unwrap_or_default()
            .and_then(|entry| entry.value);
        ensure!(
            previous.as_ref().is_none_or(|value| value.required),
            "此账号无需核对服务期限"
        );
        ensure!(!migration_required(&root, &id)?, "请先迁移云账号登录");
        Ok(Arc::new(Self {
            root,
            identity,
            id,
            profile,
            previous,
            _lock: lock,
        }))
    }

    pub fn session(self: &Arc<Self>) -> Result<Session> {
        self.verify()?;
        let original = native::read(&self.root, &self.id)?;
        let credential: Credential = serde_json::from_str(&original)?;
        let config = &self.profile.config;
        ensure!(
            credential.origin == config.origin
                && credential.account_id == config.account_id
                && credential.gateway_id == config.gateway_id
                && valid_token(&credential.device_token),
            "云账号凭据与设备不匹配"
        );
        self.verify()?;
        Ok(Session {
            check: Arc::clone(self),
            credential,
            original,
        })
    }

    fn verify(&self) -> Result<()> {
        let identity = verify_directory_after_write(&self.root, self.identity)?;
        let (data, _) = registry(&self.root)?;
        ensure!(
            data.profiles.get(&self.id) == Some(&self.profile),
            "云账号连接已变化"
        );
        verify_directory(&self.root, identity)
    }

    pub fn finish(&self, result: Result<Entitlement>) -> Result<Entitlement> {
        self.verify()?;
        let result = result.and_then(|value| value.checked(0.0));
        if let (Some(previous), Ok(next)) = (&self.previous, &result)
            && previous.server_time()? > next.server_time()?
        {
            return Ok(previous.clone());
        }
        let code = if result.is_ok() {
            ""
        } else {
            "service_status_unavailable"
        };
        let payload = serde_json::json!({
            "scope": &self.id,
            "gateway_id": &self.profile.config.gateway_id,
            "checked_at": OffsetDateTime::now_utc().unix_timestamp() as f64,
            "entitlement": result.as_ref().ok(),
            "code": code,
        });
        // Legacy accounts read the root cache only until their first scoped receipt.
        let profiles = self.root.join("cloud-profiles");
        let parent = profiles.join(&self.id);
        let profiles_id = cache_directory(&profiles)?;
        let parent_id = cache_directory(&parent)?;
        let profiles_id = verify_directory_after_write(&profiles, profiles_id)?;
        crate::replace(
            &parent.join("cloud-entitlement.json"),
            &serde_json::to_vec(&payload)?,
        )?;
        verify_directory_after_write(&parent, parent_id)?;
        verify_directory(&profiles, profiles_id)?;
        self.verify()?;
        result
    }
}

fn cache_directory(path: &Path) -> Result<LegacyFileIdentity> {
    if let Some(identity) = directory_identity(path)? {
        return Ok(identity);
    }
    fs::create_dir(path)?;
    directory_identity(path)?.context("云账号缓存目录已变化")
}

impl Session {
    pub fn origin(&self) -> &str {
        &self.check.profile.config.origin
    }

    pub fn access(&self) -> Result<&str> {
        ensure!(valid_token(&self.credential.access_token));
        Ok(&self.credential.access_token)
    }

    fn save(&mut self) -> Result<()> {
        self.check.verify()?;
        let next = Zeroizing::new(serde_json::to_string(&self.credential)?);
        native::replace(&self.check.root, &self.check.id, &self.original, &next)?;
        self.original = next;
        self.check.verify()
    }

    pub fn begin_refresh(&mut self, manual: bool) -> Result<Option<Zeroizing<Vec<u8>>>> {
        #[derive(Serialize)]
        struct Body<'a> {
            refresh_token: &'a str,
            request_id: Uuid,
        }
        if self.credential.access_deadline
            > OffsetDateTime::now_utc().unix_timestamp() as f64 + 30.0
        {
            return Ok(None);
        }
        ensure!(valid_token(&self.credential.refresh_token));
        // A lost receipt requires an explicit retry with the persisted idempotency key.
        let request_id = if let Some(id) = self.credential.refresh_request_id {
            ensure!(manual && !id.is_nil(), "请手动刷新以核对上次登录续期结果");
            id
        } else {
            let id = Uuid::new_v4();
            self.credential.refresh_request_id = Some(id);
            self.save()?;
            id
        };
        let body = Body {
            refresh_token: &self.credential.refresh_token,
            request_id,
        };
        Ok(Some(Zeroizing::new(serde_json::to_vec(&body)?)))
    }

    pub fn finish_refresh(
        &mut self,
        response: &[u8],
        started: std::time::SystemTime,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct Account {
            id: String,
        }
        #[derive(Deserialize)]
        struct Receipt<'a> {
            account: Account,
            access_token: &'a str,
            refresh_token: &'a str,
            expires_in: u32,
        }
        let result: Receipt<'_> = serde_json::from_slice(response)?;
        ensure!(
            self.credential.refresh_request_id.is_some()
                && result.account.id == self.credential.account_id
                && valid_token(result.access_token)
                && valid_token(result.refresh_token)
                && result.expires_in > 0,
            "云登录续期回执无效"
        );
        self.credential.access_token.zeroize();
        self.credential.refresh_token.zeroize();
        self.credential.access_token.push_str(result.access_token);
        self.credential.refresh_token.push_str(result.refresh_token);
        self.credential.access_deadline =
            started.duration_since(std::time::UNIX_EPOCH)?.as_secs_f64()
                + f64::from(result.expires_in);
        self.credential.refresh_request_id = None;
        self.save()
    }
}
