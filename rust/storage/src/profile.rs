use anyhow::{Context, Result, ensure};
use bridge_domain::IpAccessPolicy;
use pbkdf2::pbkdf2_hmac;
use rand::random;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use subtle::ConstantTimeEq;

pub fn secret() -> String {
    hex::encode(random::<[u8; 32]>())
}

const WINDOWS_REPLACE_RETRY_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);
const WINDOWS_REPLACE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(50);

fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x0000_0400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn ensure_replaceable_target(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() || is_link_or_reparse(&metadata) => Err(
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "私有文件不能使用符号链接"),
        ),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn retryable_windows_replace_code(raw_os_error: Option<i32>) -> bool {
    matches!(raw_os_error, Some(5 | 32 | 33))
}

fn persist_with_windows_retry<P>(
    mut temp: P,
    mut persist_once: impl FnMut(P) -> std::result::Result<(), (std::io::Error, P)>,
    allow_windows_retry: bool,
    mut elapsed: impl FnMut() -> std::time::Duration,
    mut sleep: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    loop {
        match persist_once(temp) {
            Ok(()) => return Ok(()),
            Err((error, recovered)) => {
                if !allow_windows_retry
                    || !retryable_windows_replace_code(error.raw_os_error())
                    || elapsed() >= WINDOWS_REPLACE_RETRY_WINDOW
                {
                    drop(recovered);
                    return Err(error);
                }
                temp = recovered;
                sleep(WINDOWS_REPLACE_RETRY_DELAY);
            }
        }
    }
}

pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing directory")?;
    let parent_metadata = fs::symlink_metadata(parent).context("missing directory")?;
    ensure!(
        parent_metadata.is_dir() && !is_link_or_reparse(&parent_metadata),
        "私有文件目录不能使用符号链接"
    );
    ensure_replaceable_target(path)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    let temp_path = temp.into_temp_path();
    let started = std::time::Instant::now();
    persist_with_windows_retry(
        temp_path,
        |candidate| {
            if let Err(error) = ensure_replaceable_target(path) {
                return Err((error, candidate));
            }
            candidate
                .persist(path)
                .map_err(|error| (error.error, error.path))
        },
        cfg!(windows),
        || started.elapsed(),
        std::thread::sleep,
    )?;
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub port: u16,
    #[serde(default = "default_local_access")]
    pub local_access: bool,
    #[serde(default = "default_codex_enabled")]
    pub codex_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zcode_history_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antigravity_history_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deepseek_history_identity: Option<String>,
    #[serde(default)]
    pub lan: bool,
    #[serde(default)]
    pub lan_interfaces: Option<Vec<std::net::Ipv4Addr>>,
    pub codex_home: PathBuf,
    pub auto_start: bool,
    pub language: String,
    pub username: String,
    pub session_hours: u16,
    #[serde(default)]
    pub access_policy: IpAccessPolicy,
    salt: String,
    hash: String,
}

impl Profile {
    pub fn new(home: PathBuf, port: u16, password: &str) -> Result<Self> {
        let mut profile = Self {
            codex_home: home,
            port,
            local_access: true,
            codex_enabled: true,
            zcode_history_identity: None,
            antigravity_history_identity: None,
            deepseek_history_identity: None,
            lan: false,
            lan_interfaces: None,
            auto_start: false,
            language: "zh-CN".into(),
            username: "admin".into(),
            session_hours: 12,
            access_policy: IpAccessPolicy::default(),
            salt: String::new(),
            hash: String::new(),
        };
        profile.set_password(password)?;
        Ok(profile)
    }

    pub fn set_password(&mut self, password: &str) -> Result<()> {
        ensure!(
            (12..=1000).contains(&password.chars().count()),
            "密码长度应为 12 到 1000 个字符"
        );
        self.salt = hex::encode(random::<[u8; 16]>());
        self.hash = self.derive(password)?;
        Ok(())
    }

    pub(crate) fn from_legacy_hash(legacy: LegacyProfile) -> Result<Self> {
        let profile = Self {
            codex_home: legacy.home,
            port: legacy.port,
            local_access: true,
            codex_enabled: true,
            zcode_history_identity: None,
            antigravity_history_identity: None,
            deepseek_history_identity: None,
            lan: legacy.lan,
            lan_interfaces: legacy.lan_interfaces,
            auto_start: false,
            language: legacy.language,
            username: legacy.username,
            session_hours: legacy.session_hours,
            access_policy: IpAccessPolicy::default(),
            salt: legacy.salt,
            hash: legacy.hash,
        };
        profile.validate()?;
        Ok(profile)
    }

    fn derive(&self, password: &str) -> Result<String> {
        let mut digest = [0u8; 32];
        pbkdf2_hmac::<Sha256>(
            password.as_bytes(),
            &hex::decode(&self.salt)?,
            600_000,
            &mut digest,
        );
        Ok(hex::encode(digest))
    }

    pub fn verify(&self, username: &str, password: &str) -> bool {
        self.derive(password)
            .is_ok_and(|value| bool::from(value.as_bytes().ct_eq(self.hash.as_bytes())))
            && self.username == username
    }

    pub fn auth_identity_digest(&self) -> String {
        let mut digest = Sha256::new();
        for value in [&self.username, &self.salt, &self.hash] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        hex::encode(digest.finalize())
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.codex_home.is_absolute(), "请使用绝对路径");
        if let Some(addresses) = &self.lan_interfaces {
            ensure!(
                !addresses.is_empty()
                    && addresses.len() <= 32
                    && addresses.iter().all(std::net::Ipv4Addr::is_private),
                "局域网地址无效"
            );
        }
        ensure!(
            !self.username.trim().is_empty() && self.username.len() <= 200,
            "用户名无效"
        );
        ensure!(self.session_hours <= 720, "会话时长无效");
        self.access_policy
            .validate()
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        ensure!(
            matches!(self.language.as_str(), "zh-CN" | "en"),
            "不支持的语言"
        );
        ensure!(
            hex::decode(&self.salt)?.len() == 16 && hex::decode(&self.hash)?.len() == 32,
            "配置损坏"
        );
        Ok(())
    }
}

pub(crate) struct LegacyProfile {
    pub home: PathBuf,
    pub port: u16,
    pub lan: bool,
    pub lan_interfaces: Option<Vec<std::net::Ipv4Addr>>,
    pub language: String,
    pub username: String,
    pub session_hours: u16,
    pub salt: String,
    pub hash: String,
}

#[derive(Clone)]
pub struct Directory(PathBuf, Arc<DirectoryOwnership>);

#[derive(Default)]
struct DirectoryOwnership {
    shared: AtomicBool,
    runtime: Mutex<Weak<DirectoryOwner>>,
}

struct DirectoryOwner {
    _file: File,
    writing: AtomicBool,
}
impl Drop for DirectoryOwner {
    fn drop(&mut self) {
        // A forked child can retain this open description until exec closes it.
        let _ = self._file.unlock();
    }
}

/// Keeps the external directory lease and, for shared owners, a single writer.
pub struct DirectoryLock {
    root: PathBuf,
    _file: Option<File>,
    owner: Option<Arc<DirectoryOwner>>,
    writing: bool,
}
impl Drop for DirectoryLock {
    fn drop(&mut self) {
        if let Some(file) = &self._file {
            let _ = file.unlock();
        }
        if self.writing
            && let Some(owner) = &self.owner
        {
            owner.writing.store(false, Ordering::Release);
        }
    }
}

impl Directory {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(path)?;
        ensure!(!path.symlink_metadata()?.is_symlink(), "拒绝链接资料目录");
        let root = path.canonicalize()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                root.metadata()?.permissions().mode() & 0o077 == 0,
                "资料目录须为当前用户私有（0700）"
            );
        }
        let marker = root.join(".rust-gateway-v1");
        if !marker.is_file() {
            ensure!(
                root.read_dir()?.next().is_none(),
                "请使用新的空目录，不可直接使用旧网关目录"
            );
            File::create_new(&marker)?;
        }
        ensure!(
            !root.join("gateway-control.json").try_exists()?
                && !root.join("config.json").try_exists()?,
            "拒绝与旧网关共享资料"
        );
        Ok(Self(root, Arc::default()))
    }

    pub fn root(&self) -> &Path {
        &self.0
    }

    pub fn lan_identity(&self) -> Result<Option<Vec<u8>>> {
        crate::registration_file::read_private_file(&self.0.join("lan-identity.pem"), 32 * 1024)
    }

    /// Shares one process-owned lease between the desktop and its embedded gateway.
    pub fn into_owned(self) -> Result<Self> {
        self.1.shared.store(true, Ordering::Release);
        Ok(self)
    }
    fn shared_owner(&self) -> Result<Option<Arc<DirectoryOwner>>> {
        Ok(self
            .1
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("资料目录所有权锁不可用"))?
            .upgrade())
    }
    fn file_lock(&self) -> Result<File> {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.join("gateway.lock"))?;
        lock.try_lock().context("网关正在使用此目录")?;
        Ok(lock)
    }
    pub fn lock(&self) -> Result<DirectoryLock> {
        let Some(owner) = self.shared_owner()? else {
            return Ok(DirectoryLock {
                root: self.0.clone(),
                _file: Some(self.file_lock()?),
                owner: None,
                writing: false,
            });
        };
        ensure!(
            owner
                .writing
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok(),
            "资料目录正在保存设置，请稍后重试"
        );
        Ok(DirectoryLock {
            root: self.0.clone(),
            _file: None,
            owner: Some(owner.clone()),
            writing: true,
        })
    }
    /// Runtime ownership keeps other processes out while shared writers use lock().
    pub fn runtime_lock(&self) -> Result<DirectoryLock> {
        if !self.1.shared.load(Ordering::Acquire) {
            return self.lock();
        }
        let mut slot = self
            .1
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("资料目录所有权锁不可用"))?;
        ensure!(slot.upgrade().is_none(), "网关正在使用此目录");
        let owner = Arc::new(DirectoryOwner {
            _file: self.file_lock()?,
            writing: AtomicBool::new(false),
        });
        *slot = Arc::downgrade(&owner);
        Ok(DirectoryLock {
            root: self.0.clone(),
            _file: None,
            owner: Some(owner),
            writing: false,
        })
    }

    pub fn configured(&self) -> bool {
        self.0.join("profile.json").is_file()
    }

    pub fn read(&self) -> Result<Profile> {
        let profile: Profile = serde_json::from_reader(File::open(self.0.join("profile.json"))?)?;
        profile.validate()?;
        Ok(profile)
    }

    pub fn save(&self, profile: &Profile) -> Result<()> {
        self.save_checked(profile, || Ok(()))
    }

    pub fn save_checked(
        &self,
        profile: &Profile,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.save_checked_then(profile, check, || Ok(()))
    }

    /// The final step must either publish atomically or leave its previous value intact.
    pub fn save_checked_then(
        &self,
        profile: &Profile,
        check: impl FnOnce() -> Result<()>,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        profile.validate()?;
        check()?;
        let path = self.0.join("profile.json");
        let previous = if path.try_exists()? {
            self.read()?;
            let bytes = fs::read(&path)?;
            replace(&self.0.join("profile.previous.json"), &bytes)?;
            Some(bytes)
        } else {
            None
        };
        replace(&path, &serde_json::to_vec_pretty(profile)?)?;
        if let Err(error) = publish() {
            let restored = match previous {
                Some(bytes) => replace(&path, &bytes),
                None => fs::remove_file(&path).map_err(anyhow::Error::from),
            };
            restored.context("附加设置保存失败，无法恢复原配置，请检查资料目录")?;
            return Err(error);
        }
        Ok(())
    }

    pub fn save_runtime_profile(&self, profile: &Profile) -> Result<()> {
        let _write = self.shared_owner()?.map(|_| self.lock()).transpose()?;
        self.persist_runtime_profile(profile)
    }
    pub(crate) fn save_runtime_profile_with_lock(
        &self,
        profile: &Profile,
        guard: &DirectoryLock,
    ) -> Result<()> {
        ensure!(
            guard.root == self.0 && (guard._file.is_some() || guard.writing),
            "配置写入缺少同目录写锁"
        );
        self.persist_runtime_profile(profile)
    }
    fn persist_runtime_profile(&self, profile: &Profile) -> Result<()> {
        profile.validate()?;
        let path = self.0.join("profile.json");
        let previous = fs::read(&path).context("无法读取当前网关配置")?;
        replace(&self.0.join("profile.previous.json"), &previous)?;
        replace(&path, &serde_json::to_vec_pretty(profile)?)
    }

    pub fn initialize(&self, profile: &Profile) -> Result<()> {
        let _lock = self.lock()?;
        ensure!(!self.configured(), "资料已初始化，请重新打开控制台");
        profile.validate()?;
        replace(
            &self.0.join("profile.json"),
            &serde_json::to_vec_pretty(profile)?,
        )
    }
}

fn default_codex_enabled() -> bool {
    true
}
fn default_local_access() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn short_lived_directory_lock_releases_inherited_open_description() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let guard = directory.lock()?;
        let inherited = guard._file.as_ref().unwrap().try_clone()?;
        assert!(directory.lock().is_err());
        drop(guard);
        let next = directory.lock()?;
        drop(inherited);
        assert!(directory.lock().is_err());
        drop(next);
        directory.lock()?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn runtime_lease_releases_inherited_description_after_last_writer() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?.into_owned()?;
        let outsider = Directory::open(directory.root())?;
        let runtime = directory.runtime_lock()?;
        let inherited = runtime.owner.as_ref().unwrap()._file.try_clone()?;
        let writer = directory.lock()?;
        drop(runtime);
        assert!(outsider.lock().is_err());
        drop(writer);
        let next = outsider.lock()?;
        drop(inherited);
        assert!(directory.lock().is_err());
        drop(next);
        directory.lock()?;
        Ok(())
    }

    #[test]
    fn clones_share_late_runtime_ownership_and_preserve_single_writer() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let earlier_clone = directory.clone();
        let owned = directory.into_owned()?;
        Directory::open(owned.root())?.lock()?;
        let runtime = owned.runtime_lock()?;
        assert!(owned.runtime_lock().is_err());
        let guard = earlier_clone.lock()?;
        assert!(owned.lock().is_err());
        assert!(Directory::open(owned.root())?.lock().is_err());
        drop(guard);
        owned.lock()?;
        drop(runtime);
        Directory::open(owned.root())?.lock()?;
        Ok(())
    }

    #[test]
    fn refuses_legacy_directory_and_concurrent_writers() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("new");
        let directory = Directory::open(&path)?;
        let guard = directory.lock()?;
        assert!(directory.lock().is_err());
        drop(guard);
        File::create_new(path.join("gateway-control.json"))?;
        assert!(Directory::open(&path).is_err());
        assert!(Directory::open(temp.path()).is_err());
        Ok(())
    }

    #[test]
    fn existing_profiles_default_codex_entry_to_enabled() -> Result<()> {
        let mut profile = serde_json::to_value(Profile::new(
            PathBuf::from("/tmp/codex-home"),
            8787,
            "a-long-test-password",
        )?)?;
        profile.as_object_mut().unwrap().remove("codexEnabled");
        let loaded: Profile = serde_json::from_value(profile)?;
        assert!(loaded.codex_enabled);
        Ok(())
    }

    fn staged_temp_path(parent: &Path, bytes: &[u8]) -> Result<tempfile::TempPath> {
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        Ok(temp.into_temp_path())
    }

    #[test]
    fn windows_transient_sharing_denial_retries_atomic_replace() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("config.bin");
        fs::write(&target, b"original")?;
        let temp = staged_temp_path(root.path(), b"restored")?;
        let mut attempts = 0usize;
        let mut elapsed_steps = [
            std::time::Duration::from_millis(10),
            std::time::Duration::from_millis(20),
        ]
        .into_iter();
        let mut sleeps = Vec::new();

        persist_with_windows_retry(
            temp,
            |candidate| {
                attempts += 1;
                match attempts {
                    1 => Err((std::io::Error::from_raw_os_error(5), candidate)),
                    2 => Err((std::io::Error::from_raw_os_error(32), candidate)),
                    _ => candidate
                        .persist(&target)
                        .map_err(|error| (error.error, error.path)),
                }
            },
            true,
            || elapsed_steps.next().unwrap_or(WINDOWS_REPLACE_RETRY_WINDOW),
            |delay| sleeps.push(delay),
        )?;

        assert_eq!(fs::read(&target)?, b"restored");
        assert_eq!(attempts, 3);
        assert_eq!(
            sleeps,
            vec![WINDOWS_REPLACE_RETRY_DELAY, WINDOWS_REPLACE_RETRY_DELAY]
        );
        let remaining: Vec<_> = fs::read_dir(root.path())?
            .map(|entry| entry.map(|item| item.path()))
            .collect::<std::io::Result<_>>()?;
        assert_eq!(remaining, vec![target]);
        Ok(())
    }

    #[test]
    fn windows_persistent_denial_keeps_original_and_cleans_source() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("config.bin");
        fs::write(&target, b"original")?;
        let temp = staged_temp_path(root.path(), b"uncommitted")?;
        let mut attempts = 0usize;
        let mut elapsed_steps = [
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(2),
        ]
        .into_iter();
        let mut sleeps = Vec::new();

        let error = persist_with_windows_retry(
            temp,
            |candidate| {
                attempts += 1;
                Err((std::io::Error::from_raw_os_error(5), candidate))
            },
            true,
            || elapsed_steps.next().unwrap_or(WINDOWS_REPLACE_RETRY_WINDOW),
            |delay| sleeps.push(delay),
        )
        .expect_err("persistent sharing denial must fail");

        assert_eq!(error.raw_os_error(), Some(5));
        assert_eq!(attempts, 2);
        assert_eq!(sleeps, vec![WINDOWS_REPLACE_RETRY_DELAY]);
        assert_eq!(fs::read(&target)?, b"original");
        let remaining: Vec<_> = fs::read_dir(root.path())?
            .map(|entry| entry.map(|item| item.path()))
            .collect::<std::io::Result<_>>()?;
        assert_eq!(remaining, vec![target]);
        Ok(())
    }

    #[test]
    fn other_denial_is_not_retried() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("config.bin");
        fs::write(&target, b"original")?;
        let temp = staged_temp_path(root.path(), b"uncommitted")?;
        let mut attempts = 0usize;
        let mut sleeps = Vec::new();

        let error = persist_with_windows_retry(
            temp,
            |candidate| {
                attempts += 1;
                Err((std::io::Error::from_raw_os_error(13), candidate))
            },
            true,
            || std::time::Duration::ZERO,
            |delay| sleeps.push(delay),
        )
        .expect_err("non-sharing error must not retry");

        assert_eq!(error.raw_os_error(), Some(13));
        assert_eq!(attempts, 1);
        assert!(sleeps.is_empty());
        assert_eq!(fs::read(&target)?, b"original");
        let remaining: Vec<_> = fs::read_dir(root.path())?
            .map(|entry| entry.map(|item| item.path()))
            .collect::<std::io::Result<_>>()?;
        assert_eq!(remaining, vec![target]);
        Ok(())
    }

    #[test]
    fn replace_rejects_linked_target_and_keeps_referent_unchanged() -> Result<()> {
        let root = tempfile::tempdir()?;
        let outside = root.path().join("outside.bin");
        fs::write(&outside, b"outside-original")?;
        let link = root.path().join("linked.bin");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &link)?;
            assert!(replace(&link, b"tampered").is_err());
        }
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(&outside, &link).is_ok() {
            assert!(replace(&link, b"tampered").is_err());
        }
        assert_eq!(fs::read(&outside)?, b"outside-original");
        Ok(())
    }
}
