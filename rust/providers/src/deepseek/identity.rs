use anyhow::{Context, Result, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_platform::verified_path::{
    directory_identity, file_identity, is_reparse, read_verified_file,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const CHANGED: &str = "Harness 插件身份已变化，请重新选择绑定文件";
const INVALID: &str = "Harness 插件绑定文件无效，请重新加载插件";
const UNSUPPORTED: &str = "Harness 插件协议不兼容，请在原客户端中升级插件";

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    pub revision: u32,
}

impl Plugin {
    fn verify(&self, manifest: &Value) -> Result<()> {
        let version = self.version.as_str();
        let (core, suffix) = version.split_once(['-', '+']).unwrap_or((version, ""));
        let mut components = core.split('.');
        ensure!(
            self.name == bridge_dsh_package::PACKAGE
                && self.protocol == 1
                && self.revision == bridge_dsh_package::REVISION
                && version.len() <= 128
                && (0..3).all(|_| components.next().is_some_and(
                    |part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
                ))
                && components.next().is_none()
                && (version == core || !suffix.is_empty())
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b)),
            UNSUPPORTED
        );
        ensure!(
            manifest["name"] == self.name
                && manifest["version"] == self.version
                && manifest["dshBridge"]
                    == serde_json::json!({"protocol":self.protocol,"revision":self.revision}),
            UNSUPPORTED
        );
        Ok(())
    }
}

fn manifest(package: &Path) -> Result<Value> {
    let directory = directory_identity(package)?;
    let bytes = read_verified_file(
        &package.join("package.json"),
        Some(&directory),
        256 * 1024,
        "Harness 插件清单",
    )?
    .context(UNSUPPORTED)?;
    serde_json::from_slice(&bytes).context(UNSUPPORTED)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Binding {
    protocol: u32,
    home: PathBuf,
    profile: String,
    profile_directory: PathBuf,
    directory: PathBuf,
    package_directory: PathBuf,
    instance_id: Uuid,
    plugin: Plugin,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Connection {
    instance_id: Uuid,
    endpoint: PathBuf,
    token: Zeroizing<String>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Endpoint {
    pub port: u16,
    pid: u32,
    pub generation: Uuid,
}

// Persist stable plugin identity only. A reload legitimately changes endpoint generation.
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Pinned {
    pub file: PathBuf,
    pub home: PathBuf,
    pub profile: String,
    pub instance_id: Uuid,
    directory_id: String,
    credential_digest: [u8; 32],
}

pub(super) struct Candidate {
    pub pinned: Pinned,
    pub plugin: Plugin,
    pub token: Zeroizing<String>,
    directory: LocalDirectoryIdentity,
}

pub fn private_json<T: DeserializeOwned>(
    path: &Path,
    parent: &LocalDirectoryIdentity,
) -> Result<T> {
    let metadata = path.symlink_metadata()?;
    ensure!(metadata.is_file() && !is_reparse(&metadata), INVALID);
    let before = file_identity(path, &metadata)?;
    ensure!(before.links == 1, INVALID);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.uid() == bridge_platform::secure_fs::effective_uid()
                && metadata.mode() & 0o077 == 0,
            INVALID
        );
    }
    let bytes = Zeroizing::new(
        read_verified_file(path, Some(parent), 16384, "Harness 绑定")?.context(INVALID)?,
    );
    ensure!(
        file_identity(path, &path.symlink_metadata()?)? == before,
        CHANGED
    );
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!(INVALID))
}

impl Pinned {
    pub fn read(file: &Path) -> Result<Self> {
        Ok(Candidate::read(file)?.pinned)
    }

    pub fn identity(&self) -> Result<String> {
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(self)?)))
    }

    // Inventory may describe an offline or incompatible installation. Never
    // construct a Verified connection or grant access from this observation.
    pub fn plugin_status(&self) -> Result<Value> {
        use crate::updates::Version;
        use bridge_dsh_package::{PACKAGE, REVISION, VERSION};

        let (candidate, package) = Candidate::registration(&self.file)?;
        ensure!(candidate.pinned == *self, CHANGED);
        let installed = manifest(&package)?;
        ensure!(installed["name"] == PACKAGE, INVALID);
        let version = installed["version"].as_str().context(INVALID)?;
        ensure!(
            version.len() <= 80
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b)),
            INVALID
        );
        let current = Version::parse(version.split('+').next().unwrap_or_default())?;
        let state = if installed["dshBridge"] != json!({"protocol":1,"revision":REVISION}) {
            "incompatible"
        } else if candidate.plugin.verify(&installed).is_err() {
            "reload"
        } else if current < Version::parse(VERSION)? {
            "update"
        } else {
            "compatible"
        };
        Ok(json!({"available":VERSION,"installed":version,"state":state}))
    }
}

impl Candidate {
    pub fn read(file: &Path) -> Result<Self> {
        let (candidate, package) = Self::registration(file)?;
        candidate.plugin.verify(&manifest(&package)?)?;
        Ok(candidate)
    }

    fn registration(file: &Path) -> Result<(Self, PathBuf)> {
        ensure!(
            file.file_name().is_some_and(|name| name == "binding.json"),
            INVALID
        );
        let dir = file.parent().context(INVALID)?;
        let directory = directory_identity(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = dir.symlink_metadata()?;
            ensure!(
                metadata.uid() == bridge_platform::secure_fs::effective_uid()
                    && metadata.mode() & 0o077 == 0,
                INVALID
            );
        }
        let binding: Binding = private_json(file, &directory)?;
        // The plugin writes realpath() names. A Windows picker may return an
        // 8.3 alias, so compare with the path of the verified directory handle.
        let canonical = Path::new(&directory.canonical_path);
        ensure!(
            binding.protocol == 1
                && binding.instance_id.get_version_num() == 4
                && !binding.profile.is_empty()
                && binding.profile.len() <= 255
                && !binding.profile.chars().any(char::is_control)
                && !binding.profile.contains(['/', '\\', ':'])
                && !matches!(binding.profile.as_str(), "." | "..")
                && binding.directory == canonical
                && binding.profile_directory.join("codex-mobile-bridge") == canonical
                && binding.home.join("profiles").join(&binding.profile)
                    == binding.profile_directory,
            INVALID
        );
        let connection: Connection = private_json(&dir.join("connection.json"), &directory)?;
        ensure!(
            connection.instance_id == binding.instance_id
                && connection.endpoint == canonical.join("endpoint.json")
                && connection.token.len() == 64
                && connection
                    .token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            INVALID
        );
        let pinned = Pinned {
            file: file.to_owned(),
            home: binding.home,
            profile: binding.profile,
            instance_id: binding.instance_id,
            directory_id: directory.object_id.clone(),
            credential_digest: Sha256::digest(connection.token.as_bytes()).into(),
        };
        let candidate = Self {
            pinned,
            plugin: binding.plugin,
            token: connection.token,
            directory,
        };
        Ok((candidate, binding.package_directory))
    }

    pub fn endpoint(&self) -> Result<Endpoint> {
        let path = self.pinned.file.with_file_name("endpoint.json");
        let value: Endpoint =
            private_json(&path, &self.directory).context("请在原客户端中重新加载 Harness 插件")?;
        ensure!(
            value.port != 0 && value.pid != 0 && !value.generation.is_nil(),
            INVALID
        );
        Ok(value)
    }
}

pub fn discover(home: &Path) -> Result<Vec<Pinned>> {
    let profiles = home.join("profiles");
    if !profiles.try_exists()? {
        return Ok(vec![]);
    }
    let expected = directory_identity(&profiles)?;
    let canonical_profiles = Path::new(&expected.canonical_path);
    let mut candidates = Vec::new();
    for (index, entry) in fs::read_dir(&profiles)?.enumerate() {
        ensure!(index < 1024, "Harness 档案数量超过限制");
        let entry = entry?;
        if !entry.file_type()?.is_dir() || is_reparse(&entry.path().symlink_metadata()?) {
            continue;
        }
        let file = entry
            .path()
            .join("codex-mobile-bridge")
            .join("binding.json");
        if let Ok(candidate) = Candidate::read(&file)
            && candidate.pinned.home.join("profiles") == canonical_profiles
        {
            candidates.push(candidate.pinned);
        }
    }
    ensure!(directory_identity(&profiles)? == expected, CHANGED);
    candidates.sort_by(|a, b| a.profile.cmp(&b.profile));
    Ok(candidates)
}
