//! Private desktop registrations. Legacy files are only inputs to the first snapshot.
use crate::{
    Directory,
    registration_file::{read_registration_entries, read_registration_file},
    replace,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "client-profiles.json";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_PROFILES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientFamily {
    Codex,
    Claude,
    Deepseek,
}

impl ClientFamily {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Deepseek => "deepseek",
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::Codex => "codex-local",
            Self::Claude | Self::Deepseek => "desktop-profile",
        }
    }

    pub fn registration_id(self, home: &Path) -> Result<String> {
        let path = home.to_str().context("配置目录编码无效")?;
        ensure!(
            home.is_absolute() && !path.chars().any(char::is_control),
            "配置目录无效"
        );
        // The existing registry hashes os.path.normcase(str(home)).
        #[cfg(windows)]
        let path = path.replace('/', "\\").to_lowercase();
        let hash = Sha256::digest(path.as_bytes());
        Ok(format!("{}:{}", self.name(), hex::encode(&hash[..16])))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientProfile {
    pub id: String,
    pub family: ClientFamily,
    pub label: String,
    pub home: PathBuf,
    pub object_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u32,
    entries: Vec<ClientProfile>,
}

fn check_entries(entries: &[ClientProfile]) -> Result<()> {
    let mut ids = HashSet::new();
    let mut codex_count = 0;
    for row in entries {
        ensure!(
            row.id == row.family.registration_id(&row.home)? && ids.insert(&row.id),
            "独立客户端登记身份无效或重复"
        );
        ensure!(
            !row.object_id.is_empty() && row.object_id.len() <= 128,
            "独立客户端目录身份无效"
        );
        ensure!(
            row.label.trim() == row.label
                && (1..=80).contains(&row.label.chars().count())
                && !row.label.chars().any(char::is_control),
            "请输入 1–80 字的接入名称，不能包含控制字符"
        );
        if row.family == ClientFamily::Codex {
            codex_count += 1;
        }
    }
    ensure!(codex_count <= MAX_PROFILES, "最多登记 16 个 Codex 入口");
    ensure!(
        entries.len() - codex_count <= MAX_PROFILES,
        "最多登记 16 个独立桌面客户端配置"
    );
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyEntry {
    id: String,
    label: Option<String>,
    home: Option<PathBuf>,
    family: Option<ClientFamily>,
    kind: Option<String>,
    directory_identity: Option<(u64, u128)>,
    roots: Option<LegacyRoots>,
}

#[derive(Deserialize)]
struct LegacyRoots {
    home: LegacyRoot,
}

#[derive(Deserialize)]
struct LegacyRoot {
    path: PathBuf,
    identity: (u64, u128),
}

impl LegacyEntry {
    fn into_profile(self, family: ClientFamily) -> Result<ClientProfile> {
        ensure!(
            self.kind.as_deref() == Some(family.kind()),
            "旧配置与客户端类型不匹配"
        );
        let home = self.home.context("旧配置缺少目录")?;
        let (device, index) = if family == ClientFamily::Codex {
            self.directory_identity.context("旧配置目录缺少身份")?
        } else {
            let saved = self.roots.context("旧桌面配置缺少目录声明")?.home;
            ensure!(saved.path == home, "旧桌面配置目录记录不一致");
            saved.identity
        };
        #[cfg(windows)]
        let object_id = format!("windows:{device:08x}:{index:016x}");
        #[cfg(not(windows))]
        let object_id = format!("unix:{device:x}:{index:x}");
        Ok(ClientProfile {
            id: self.id,
            family,
            label: self.label.context("旧配置缺少名称")?,
            home,
            object_id,
        })
    }
}

fn legacy_entries(legacy: &Path) -> Result<Vec<ClientProfile>> {
    let mut entries = Vec::new();
    for row in read_registration_entries::<LegacyEntry>(&legacy.join("codex-entries"), MAX_BYTES)? {
        if row.kind.as_deref() == Some("codex-local") {
            entries.push(row.into_profile(ClientFamily::Codex)?);
        } else {
            ensure!(
                row.id.starts_with("wsl:")
                    && row.kind.as_deref().is_none_or(|kind| kind == "wsl-cli"),
                "未知的旧 Codex 入口类型"
            );
        }
    }
    for row in
        read_registration_entries::<LegacyEntry>(&legacy.join("client-instances"), MAX_BYTES)?
    {
        let family = row.family.context("旧独立客户端类型无效")?;
        ensure!(family != ClientFamily::Codex, "旧桌面配置目录记录不一致");
        entries.push(row.into_profile(family)?);
    }
    Ok(entries)
}

impl Directory {
    pub fn client_profiles(&self, legacy: Option<&Path>) -> Result<Vec<ClientProfile>> {
        let bytes = read_registration_file(&self.root().join(FILE_NAME), MAX_BYTES)?;
        let entries = if let Some(bytes) = bytes {
            let registry: Registry =
                serde_json::from_slice(&bytes).context("客户端登记格式无效")?;
            ensure!(registry.version == 1, "不支持的客户端登记版本");
            registry.entries
        } else if let Some(root) = legacy {
            legacy_entries(root)?
        } else {
            Vec::new()
        };
        check_entries(&entries)?;
        Ok(entries)
    }

    pub fn update_client_profiles<T>(
        &self,
        legacy: Option<&Path>,
        update: impl FnOnce(&mut Vec<ClientProfile>) -> Result<T>,
    ) -> Result<T> {
        let _lock = self.lock()?;
        let mut entries = self.client_profiles(legacy)?;
        let result = update(&mut entries)?;
        check_entries(&entries)?;
        let bytes = serde_json::to_vec(&Registry {
            version: 1,
            entries,
        })?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "客户端登记超过大小限制");
        replace(&self.root().join(FILE_NAME), &bytes)?;
        Ok(result)
    }
}
