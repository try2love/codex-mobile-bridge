use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_providers::updates::{REPOSITORY, Version};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) const MANIFEST: &str = "bridge-rust-update.json";
pub(super) const INSTALL_MANIFEST: &str = "bridge-rust-windows-install.json";
pub(super) const MAX_SIGNATURE_FILE: u64 = 256 * 1024;
pub(super) const MAX_ARCHIVE: u64 = 1024 * 1024 * 1024;
const PUBLIC_KEY: &str = include_str!("../../../../desktop/features/updates/update-public-key.pem");

pub(super) fn release_key() -> Result<Vec<u8>> {
    let body: String = PUBLIC_KEY
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    STANDARD.decode(body).context("应用内置发布公钥无效")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Channel {
    Stable,
    Preview,
}

impl Channel {
    pub(super) fn for_version(version: &Version) -> Self {
        if version.stable() {
            Self::Stable
        } else {
            Self::Preview
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub(super) os: &'static str,
    pub(super) platform: &'static str,
    pub(super) arch: &'static str,
    pub(super) format: &'static str,
}

impl Target {
    pub(super) fn host() -> Option<Self> {
        let (os, platform, format) = match std::env::consts::OS {
            "windows" => ("windows", "win32", "zip"),
            "macos" => ("macos", "darwin", "zip"),
            "linux" => ("linux", "linux", "tar.gz"),
            _ => return None,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" if os != "windows" => "arm64",
            _ => return None,
        };
        Some(Self {
            os,
            platform,
            arch,
            format,
        })
    }

    pub(super) fn name(self) -> String {
        format!("bridge-desktop-{}-{}.{}", self.os, self.arch, self.format)
    }
}

#[derive(Clone)]
pub(super) struct Release {
    pub(super) id: Uuid,
    pub(super) key: Version,
    pub(super) version: String,
    pub(super) channel: Channel,
    pub(super) archive: Asset,
    pub(super) installer: Option<Asset>,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Asset {
    pub(super) name: String,
    platform: String,
    architecture: String,
    format: String,
    pub(super) size: u64,
    pub(super) sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    runtime: String,
    identifier: String,
    version: String,
    purpose: String,
    notes: String,
    assets: BTreeMap<String, Asset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallManifest {
    schema: u32,
    runtime: String,
    identifier: String,
    version: String,
    purpose: String,
    protocol: String,
    profile: String,
    archive: Asset,
    installer: Asset,
}

pub(super) fn setup_name(version: &str) -> String {
    format!("Codex-Mobile-Bridge-{version}-Windows-x64-Setup.exe")
}

fn authenticated_payload(bytes: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    const INVALID: &str = "更新清单签名无效。";
    ensure!(bytes.len() as u64 <= MAX_SIGNATURE_FILE, INVALID);
    let envelope: Envelope = serde_json::from_slice(bytes).context(INVALID)?;
    let payload = STANDARD.decode(envelope.payload).context(INVALID)?;
    let signature = STANDARD.decode(envelope.signature).context(INVALID)?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&payload, &signature)
        .map_err(|_| anyhow::anyhow!(INVALID))?;
    Ok(payload)
}

fn release_url(version: &str, name: &str) -> String {
    format!("{REPOSITORY}/releases/download/v{version}/{name}")
}

pub(super) fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn listed_asset<'a>(assets: &'a [Value], name: &str, version: &str) -> Result<Option<&'a Value>> {
    let mut matching = assets.iter().filter(|asset| asset["name"] == name);
    let Some(asset) = matching.next() else {
        return Ok(None);
    };
    ensure!(matching.next().is_none(), "发布资产重复");
    ensure!(
        asset["browser_download_url"] == release_url(version, name),
        "更新地址未通过来源检查。"
    );
    Ok(Some(asset))
}

impl Asset {
    fn listed(asset: &Value, name: String, target: Target, format: &str) -> Result<Self> {
        let size = asset["size"].as_u64().unwrap_or_default();
        let digest = asset["digest"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
            .unwrap_or_default();
        ensure!(
            (1..=MAX_ARCHIVE).contains(&size) && valid_digest(digest),
            "更新包校验信息不完整。"
        );
        Ok(Self {
            name,
            platform: target.os.into(),
            architecture: target.arch.into(),
            format: format.into(),
            size,
            sha256: digest.into(),
        })
    }
}

impl Release {
    pub(super) fn parse(row: &Value, target: Target) -> Result<Option<(Version, Self)>> {
        let Some(version) = row["tag_name"]
            .as_str()
            .and_then(|tag| tag.strip_prefix('v'))
        else {
            return Ok(None);
        };
        let Ok(key) = Version::parse(version) else {
            return Ok(None);
        };
        if row["draft"] != false {
            return Ok(None);
        }
        let Some(assets) = row["assets"].as_array() else {
            return Ok(None);
        };
        let name = target.name();
        let Some(archive) = listed_asset(assets, &name, version)? else {
            return Ok(None);
        };
        let Some(manifest) = listed_asset(assets, MANIFEST, version)? else {
            bail!("此归档缺少 Rust 发布签名。")
        };
        ensure!(row["prerelease"] == !key.stable(), "发布渠道与标签不匹配。");
        ensure!(
            (1..=MAX_SIGNATURE_FILE).contains(&manifest["size"].as_u64().unwrap_or_default()),
            "更新包校验信息不完整。"
        );
        let installer = if target.os == "windows"
            && target.arch == "x64"
            && let Some(signature) = listed_asset(assets, INSTALL_MANIFEST, version)?
        {
            ensure!(
                (1..=MAX_SIGNATURE_FILE).contains(&signature["size"].as_u64().unwrap_or_default()),
                "安装清单大小无效。"
            );
            let setup = setup_name(version);
            let item =
                listed_asset(assets, &setup, version)?.context("缺少对应的 Windows 安装包。")?;
            Some(Asset::listed(item, setup, target, "exe")?)
        } else {
            None
        };
        let release = Self {
            id: Uuid::new_v4(),
            key: key.clone(),
            version: version.into(),
            channel: Channel::for_version(&key),
            archive: Asset::listed(archive, name, target, target.format)?,
            installer,
        };
        Ok(Some((key, release)))
    }

    pub(super) fn summary(&self) -> Value {
        json!({"version":self.version, "channel":self.channel, "assets":[{
            "id":self.id, "name":self.archive.name, "size":self.archive.size, "format":self.archive.format
        }]})
    }

    pub(super) fn manifest_url(&self) -> String {
        release_url(&self.version, MANIFEST)
    }

    pub(super) fn archive_url(&self) -> String {
        release_url(&self.version, &self.archive.name)
    }

    pub(super) fn install_manifest_url(&self) -> String {
        release_url(&self.version, INSTALL_MANIFEST)
    }

    // Only this second signature authorizes opening Setup. The ZIP and
    // installer must have been signed for the same release and profile.
    pub(super) fn verify_installer(&self, bytes: &[u8], key: &[u8]) -> Result<Self> {
        let payload = authenticated_payload(bytes, key)?;
        let manifest: InstallManifest =
            serde_json::from_slice(&payload).context("安装清单格式无效。")?;
        ensure!(
            manifest.schema == 1
                && manifest.runtime == "rust-tauri"
                && manifest.identifier == env!("BRIDGE_PRODUCT_IDENTIFIER")
                && manifest.purpose == "windows-install"
                && manifest.protocol == "nsis-user-swap-v1"
                && manifest.profile == "rust-gateway-v1"
                && manifest.version == self.version
                && manifest.archive == self.archive
                && self.installer.as_ref() == Some(&manifest.installer),
            "安装签名与所选版本不匹配。"
        );
        Ok(Self {
            archive: manifest.installer,
            installer: None,
            ..self.clone()
        })
    }

    pub(super) fn verify(&self, bytes: &[u8], key: &[u8]) -> Result<String> {
        let payload = authenticated_payload(bytes, key)?;
        let manifest: Manifest = serde_json::from_slice(&payload).context("更新清单格式无效。")?;
        let target = format!("{}-{}", self.archive.platform, self.archive.architecture);
        ensure!(
            manifest.schema == 1
                && manifest.runtime == "rust-tauri"
                && manifest.identifier == env!("BRIDGE_PRODUCT_IDENTIFIER")
                && manifest.purpose == "download"
                && manifest.version == self.version
                && manifest.assets.get(&target) == Some(&self.archive),
            "发布签名与所选安装包不匹配。"
        );
        Ok(manifest.notes.chars().take(20_000).collect())
    }
}
