use anyhow::{Context, Result, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_platform::verified_path::{
    directory_identity, file_identity, is_reparse, read_verified_file,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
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
    fn verify(&self, package: &Path) -> Result<()> {
        let version = self.version.as_str();
        let (core, suffix) = version.split_once(['-', '+']).unwrap_or((version, ""));
        let mut components = core.split('.');
        ensure!(
            self.name == bridge_dsh_package::PACKAGE
                && self.protocol == 1
                && matches!(self.revision, 9 | 11 | 12)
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
        let directory = directory_identity(package)?;
        let manifest = read_verified_file(
            &package.join("package.json"),
            Some(&directory),
            256 * 1024,
            "Harness 插件清单",
        )?
        .context(UNSUPPORTED)?;
        let manifest: Value = serde_json::from_slice(&manifest).context(UNSUPPORTED)?;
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
    plugin: Option<Plugin>,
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
    pub plugin: Option<Plugin>,
    pub revision: u32,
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

pub fn verify_legacy_package(package: &Path) -> Result<u32> {
    // The largest previously exported manifest includes the upstream scripts and CRLF.
    const LEGACY_MANIFEST_MAX_BYTES: usize = 991;
    // The old host and its manifest must come from the same reviewed revision.
    const HOST_11: [&str; 2] = [
        "9e37a72c384214cf47ca320be771bda6bfc9c37d5bbe98fff8042acc4c995ae2",
        "2cc525a5a2bfe24054b5295fdc39bc0e5e5b87df3323875c9c828438fbf210f0",
    ];
    const MANIFEST_11: [&str; 4] = [
        "df14310b5c3cfb12bbd57ba1750ca26fbd030589083a8af62a22bec88897d1f7",
        "c0a1297351e558292656063b913744515d9644875e41c9389bf8fa05d40d2f1d",
        "9f5b7c2fd155049f6fedef338f77706845a567819f5bd59c1f85dd4bfd48bcb0",
        "87a2083b855ae0967fbd09216156f13d7f4bbb63b018c64f7166f27f7c0c3d10",
    ];
    const DEVELOPMENT_MANIFEST_12: [&str; 2] = [
        "8a385514eb7165134387b41cdf78891878c3cab1d06ee7e2ab6b36210328b3ec",
        "ca56bd16f844663d0cf4eae7529e851af173489c2f4d58ebbe73fd0c32dbbd8e",
    ];
    let mut host_revision = 12;
    let mut manifest_revision = 12;
    let parent = directory_identity(package)?;
    for (name, expected) in bridge_dsh_package::LEGACY_SOURCES {
        let limit = if name == "package.json" {
            expected.len().max(LEGACY_MANIFEST_MAX_BYTES)
        } else {
            expected.len()
        };
        let bytes = read_verified_file(
            &package.join(name),
            Some(&parent),
            limit as u64,
            "Harness 插件",
        )?
        .context(UNSUPPORTED)?;
        if bytes != expected {
            let digest = hex::encode(Sha256::digest(&bytes));
            match name {
                "host.mjs" if HOST_11.contains(&digest.as_str()) => host_revision = 11,
                "package.json" if MANIFEST_11.contains(&digest.as_str()) => manifest_revision = 11,
                "package.json" if DEVELOPMENT_MANIFEST_12.contains(&digest.as_str()) => {}
                _ => anyhow::bail!(UNSUPPORTED),
            }
        }
    }
    ensure!(host_revision == manifest_revision, UNSUPPORTED);
    Ok(host_revision)
}

impl Pinned {
    pub fn read(file: &Path) -> Result<Self> {
        Ok(Candidate::read(file)?.pinned)
    }

    pub fn identity(&self) -> Result<String> {
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(self)?)))
    }
}

impl Candidate {
    pub fn read(file: &Path) -> Result<Self> {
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
        let revision = if let Some(plugin) = &binding.plugin {
            plugin.verify(&binding.package_directory)?;
            plugin.revision
        } else {
            verify_legacy_package(&binding.package_directory)?
        };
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
        Ok(Self {
            pinned,
            plugin: binding.plugin,
            revision,
            token: connection.token,
            directory,
        })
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
