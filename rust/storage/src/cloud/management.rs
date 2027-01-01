use super::session::{Credential, read_secret, write_secret};
use super::{
    Config, LegacyFileIdentity, Profile, Registry, directory_identity, exact_origin, registry,
};
use crate::registration_file::verify_directory_after_write;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

pub struct AccountStore {
    pub(super) root: PathBuf,
    pub(super) identity: LegacyFileIdentity,
    data: Registry,
    disk: Vec<u8>,
    _lock: File,
}
pub struct Enrollment {
    pub profile_id: String,
    pub origin: String,
    pub account_id: Uuid,
    pub gateway_id: Uuid,
    pub control_private: Zeroizing<String>,
    pub generation: u64,
    pub previous_access: Zeroizing<String>,
}
pub struct Logout {
    pub origin: String,
    pub access_token: Zeroizing<String>,
    pub credential_clear_error: Option<&'static str>,
}
fn key() -> Value {
    let bytes = Zeroizing::new(rand::random::<[u8; 32]>());
    json!(STANDARD.encode(bytes.as_ref()))
}
fn matches(secret: &Credential, config: &Config) -> bool {
    secret.origin == config.origin
        && secret.account_id == config.account_id
        && secret.gateway_id == config.gateway_id
}
impl AccountStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_owned();
        let identity = directory_identity(&root)?.context("云账号资料目录已变化")?;
        let lock = super::session::account_lock(&root)?;
        let identity = verify_directory_after_write(&root, identity)?;
        let (data, _) = registry(&root)?;
        let disk = serde_json::to_vec(&data)?;
        Ok(Self {
            root,
            identity,
            data,
            disk,
            _lock: lock,
        })
    }
    fn advance(&mut self) -> Result<u64> {
        ensure!(self.data.generation < (1_u64 << 53) - 2, "云账号代次已耗尽");
        self.data.generation += 1;
        Ok(self.data.generation)
    }
    fn publish(&mut self) -> Result<()> {
        self.identity = verify_directory_after_write(&self.root, self.identity)?;
        let (current, _) = registry(&self.root)?;
        ensure!(
            serde_json::to_vec(&current)? == self.disk,
            "云账号登记已变化，请刷新"
        );
        let bytes = serde_json::to_vec_pretty(&self.data)?;
        ensure!(bytes.len() <= 1024 * 1024, "云账号登记超过上限");
        crate::replace(&self.root.join("cloud-profiles.json"), &bytes)?;
        self.identity = verify_directory_after_write(&self.root, self.identity)?;
        self.disk = serde_json::to_vec(&self.data)?;
        Ok(())
    }
    pub(super) fn profile(&self, id: &str, generation: u64) -> Result<Profile> {
        let profile = self.data.profiles.get(id).context("云账号已变化")?;
        ensure!(
            profile.connection_generation == generation,
            "云账号连接已变化，请刷新"
        );
        Ok(profile.clone())
    }
    pub fn check(&self, id: &str, generation: u64) -> Result<()> {
        self.profile(id, generation)?;
        Ok(())
    }
    pub fn reserve(
        &mut self,
        origin: &str,
        login: &str,
        response: &[u8],
        selected: Option<(&str, u64)>,
    ) -> Result<Enrollment> {
        #[derive(Deserialize)]
        struct Account {
            id: Uuid,
            #[serde(default)]
            login: String,
        }
        #[derive(Deserialize)]
        struct Login {
            account: Account,
            access_token: Zeroizing<String>,
            refresh_token: Zeroizing<String>,
            expires_in: u32,
        }
        exact_origin(origin)?;
        let mut reply: Login = serde_json::from_slice(response)?;
        ensure!(
            !reply.account.id.is_nil() && reply.expires_in > 0,
            "云登录回执身份无效"
        );
        for token in [&reply.access_token, &reply.refresh_token] {
            ensure!(
                (1..=4096).contains(&token.len())
                    && token.bytes().all(|byte| byte.is_ascii_graphic()),
                "云登录回执令牌无效"
            );
        }
        let mut config = Config {
            origin: origin.into(),
            account_id: reply.account.id.to_string(),
            gateway_id: Uuid::new_v4().to_string(),
            login: if reply.account.login.is_empty() {
                login.into()
            } else {
                reply.account.login
            },
            enabled: true,
        };
        let id = config.id()?;
        ensure!(
            self.data.profiles.contains_key(&id) || self.data.profiles.len() < 32,
            "云账号数量超过上限"
        );
        ensure!(
            selected.is_none_or(|(selected, _)| selected == id),
            "登录账号与所选云账号不一致"
        );
        if let Some((id, generation)) = selected {
            self.profile(id, generation)?;
        }
        let previous_profile = self.data.profiles.get(&id).cloned();
        let previous = read_secret(&self.root, &id)?;
        let mut secret: Credential = if let Some(previous) = &previous {
            let secret: Credential = serde_json::from_str(previous)?;
            ensure!(
                secret.origin == origin && secret.account_id == config.account_id,
                "云凭据所属账号不一致"
            );
            if let Some(profile) = &previous_profile {
                ensure!(matches(&secret, &profile.config), "云设备身份已变化");
            }
            secret
        } else {
            ensure!(
                previous_profile
                    .as_ref()
                    .is_none_or(|profile| profile.enrollment_pending),
                "云账号私钥缺失，请核对系统安全存储"
            );
            let gateway = previous_profile
                .as_ref()
                .map(|profile| profile.config.gateway_id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            Credential {
                origin: origin.into(),
                account_id: config.account_id.clone(),
                gateway_id: gateway,
                device_token: String::new(),
                access_token: String::new(),
                refresh_token: String::new(),
                access_deadline: 0.0,
                refresh_request_id: None,
                other: BTreeMap::from([
                    ("control_private".into(), key()),
                    ("preview_private".into(), key()),
                ]),
            }
        };
        for name in ["control_private", "preview_private"] {
            let value = secret
                .other
                .get(name)
                .and_then(Value::as_str)
                .context("云设备私钥缺失")?;
            ensure!(STANDARD.decode(value)?.len() == 32, "云设备私钥无效");
        }
        config.gateway_id = secret.gateway_id.clone();
        let generation = self.advance()?;
        self.data.profiles.insert(
            id.clone(),
            Profile {
                config,
                connection_enabled: false,
                connection_generation: generation,
                enrollment_pending: true,
            },
        );
        self.publish()?;
        let previous_access = Zeroizing::new(std::mem::take(&mut secret.access_token));
        secret.refresh_token.zeroize();
        secret.access_token = std::mem::take(&mut *reply.access_token);
        secret.refresh_token = std::mem::take(&mut *reply.refresh_token);
        secret.access_deadline =
            time::OffsetDateTime::now_utc().unix_timestamp() as f64 + f64::from(reply.expires_in);
        secret.refresh_request_id = None;
        let next = Zeroizing::new(serde_json::to_string(&secret)?);
        write_secret(
            &self.root,
            &id,
            previous.as_deref().map(String::as_str),
            &next,
        )?;
        self.identity = verify_directory_after_write(&self.root, self.identity)?;
        Ok(Enrollment {
            profile_id: id,
            origin: origin.into(),
            account_id: reply.account.id,
            gateway_id: Uuid::parse_str(&secret.gateway_id)?,
            control_private: Zeroizing::new(
                secret.other["control_private"]
                    .as_str()
                    .context("云设备私钥缺失")?
                    .into(),
            ),
            generation,
            previous_access,
        })
    }
    pub fn finish(
        &mut self,
        enrollment: &Enrollment,
        device: Uuid,
        account: Uuid,
        token: &str,
    ) -> Result<()> {
        let mut profile = self.profile(&enrollment.profile_id, enrollment.generation)?;
        ensure!(
            profile.enrollment_pending
                && device == enrollment.gateway_id
                && account == enrollment.account_id
                && (32..=4096).contains(&token.len())
                && token.bytes().all(|byte| byte.is_ascii_graphic()),
            "云设备登记回执不匹配"
        );
        let previous =
            read_secret(&self.root, &enrollment.profile_id)?.context("云设备凭据缺失")?;
        let mut secret: Credential = serde_json::from_str(&previous)?;
        ensure!(matches(&secret, &profile.config), "云设备身份已变化");
        secret.device_token.zeroize();
        secret.device_token = token.into();
        let next = Zeroizing::new(serde_json::to_string(&secret)?);
        write_secret(&self.root, &enrollment.profile_id, Some(&previous), &next)?;
        profile.enrollment_pending = false;
        profile.connection_enabled = true;
        profile.connection_generation = self.advance()?;
        self.data
            .profiles
            .insert(enrollment.profile_id.clone(), profile);
        self.publish()
    }
    pub fn set_enabled(&mut self, id: &str, generation: u64, enabled: bool) -> Result<()> {
        let mut profile = self.profile(id, generation)?;
        ensure!(
            !enabled || !profile.enrollment_pending,
            "请先完成云账号登录"
        );
        profile.connection_enabled = enabled;
        profile.connection_generation = self.advance()?;
        self.data.profiles.insert(id.to_owned(), profile);
        self.publish()
    }
    pub fn logout(&mut self, id: &str, generation: u64) -> Result<Logout> {
        let profile = self.profile(id, generation)?;
        self.data.profiles.remove(id);
        self.advance()?;
        self.publish()?;
        let mut result = Logout {
            origin: profile.config.origin.clone(),
            access_token: Zeroizing::new(String::new()),
            credential_clear_error: None,
        };
        let cleared = (|| -> Result<()> {
            let Some(previous) = read_secret(&self.root, id)? else {
                return Ok(());
            };
            let mut secret: Credential = serde_json::from_str(&previous)?;
            ensure!(matches(&secret, &profile.config), "云凭据所属账号不一致");
            result.access_token = Zeroizing::new(std::mem::take(&mut secret.access_token));
            secret.refresh_token.zeroize();
            secret.device_token.zeroize();
            secret.refresh_request_id = None;
            let next = Zeroizing::new(serde_json::to_string(&secret)?);
            write_secret(&self.root, id, Some(&previous), &next)
        })();
        if cleared.is_err() {
            result.credential_clear_error = Some("native_vault_unavailable");
        }
        Ok(result)
    }
}
