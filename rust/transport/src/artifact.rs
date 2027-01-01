use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const MAX_ARTIFACT_SIZE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HelperTarget {
    LinuxX64,
    LinuxArm64,
    MacosX64,
    MacosArm64,
}

impl HelperTarget {
    pub fn packaged() -> Result<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows" | "linux", "x86_64") => Ok(Self::LinuxX64),
            ("linux", "aarch64") => Ok(Self::LinuxArm64),
            ("macos", "x86_64") => Ok(Self::MacosX64),
            ("macos", "aarch64") => Ok(Self::MacosArm64),
            _ => anyhow::bail!("no packaged helper for this client platform"),
        }
    }

    pub fn platform(self) -> &'static str {
        match self {
            Self::LinuxX64 | Self::LinuxArm64 => "linux",
            Self::MacosX64 | Self::MacosArm64 => "macos",
        }
    }

    pub fn architecture(self) -> &'static str {
        match self {
            Self::LinuxX64 | Self::MacosX64 => "x86_64",
            Self::LinuxArm64 | Self::MacosArm64 => "aarch64",
        }
    }

    pub fn resource_name(self) -> &'static str {
        match self {
            Self::LinuxX64 => "bridge-remote-linux-x64",
            Self::LinuxArm64 => "bridge-remote-linux-arm64",
            Self::MacosX64 => "bridge-remote-macos-x64",
            Self::MacosArm64 => "bridge-remote-macos-arm64",
        }
    }

    pub(crate) fn uname(self) -> &'static str {
        match self {
            Self::LinuxX64 => "Linux:x86_64",
            Self::LinuxArm64 => "Linux:aarch64",
            Self::MacosX64 => "Darwin:x86_64",
            Self::MacosArm64 => "Darwin:arm64",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelperArtifact {
    target: HelperTarget,
    directory: PathBuf,
    executable: PathBuf,
    version: String,
    digest: String,
    size: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    format_version: u16,
    version: String,
    platform: String,
    architecture: String,
    executable: String,
    sha256: String,
    size: u64,
}

impl HelperArtifact {
    pub fn for_package(executable: &Path) -> Result<Self> {
        ensure!(executable.is_absolute(), "invalid package executable path");
        let parent = executable
            .parent()
            .context("missing executable directory")?;
        #[cfg(target_os = "macos")]
        let resources = {
            ensure!(
                parent.ends_with("Contents/MacOS"),
                "invalid application bundle"
            );
            parent
                .parent()
                .context("missing bundle directory")?
                .join("Resources")
        };
        #[cfg(not(target_os = "macos"))]
        let resources = parent.join("resources");
        let target = HelperTarget::packaged()?;
        let remote = resources.join("remote");
        for directory in [&resources, &remote] {
            let metadata = std::fs::symlink_metadata(directory)?;
            ensure!(
                metadata.is_dir() && !is_link(&metadata),
                "invalid package resource path"
            );
        }
        let artifact = Self::load(remote.join(target.resource_name()), target)?;
        ensure!(
            artifact.version() == env!("CARGO_PKG_VERSION"),
            "packaged helper version mismatch"
        );
        Ok(artifact)
    }

    pub fn load_linux_x64(directory: impl AsRef<Path>) -> Result<Self> {
        Self::load(directory, HelperTarget::LinuxX64)
    }

    fn load(directory: impl AsRef<Path>, target: HelperTarget) -> Result<Self> {
        let directory = directory.as_ref();
        let metadata = std::fs::symlink_metadata(directory)
            .context("remote helper resource directory is unavailable")?;
        ensure!(
            metadata.is_dir() && !is_link(&metadata),
            "remote helper resource directory must be a real directory"
        );
        let directory = directory.canonicalize()?;
        let manifest_path = directory.join("bridge-remote.manifest.json");
        let manifest_metadata = std::fs::symlink_metadata(&manifest_path)
            .context("remote helper manifest is unavailable")?;
        ensure!(
            manifest_metadata.is_file() && !is_link(&manifest_metadata),
            "remote helper manifest must be a regular file"
        );
        ensure!(
            manifest_metadata.len() <= 64 * 1024,
            "remote helper manifest is too large"
        );
        let manifest: Manifest = serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
        ensure!(
            manifest.format_version == 1
                && manifest.platform == target.platform()
                && manifest.architecture == target.architecture()
                && manifest.executable == "bridge-remote",
            "unsupported remote helper manifest"
        );
        ensure!(
            valid_version(&manifest.version),
            "invalid remote helper version"
        );
        ensure!(
            manifest.sha256.len() == 64
                && manifest.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
                && manifest
                    .sha256
                    .bytes()
                    .all(|byte| !byte.is_ascii_uppercase()),
            "invalid remote helper digest"
        );
        ensure!(
            manifest.size > 0 && manifest.size <= MAX_ARTIFACT_SIZE,
            "invalid remote helper size"
        );

        let executable = directory.join("bridge-remote");
        let executable_metadata = std::fs::symlink_metadata(&executable)
            .context("remote helper executable is unavailable")?;
        ensure!(
            executable_metadata.is_file()
                && !is_link(&executable_metadata)
                && executable_metadata.len() == manifest.size,
            "remote helper executable does not match its manifest"
        );
        let executable = executable.canonicalize()?;
        ensure!(
            executable.parent() == Some(directory.as_path()),
            "remote helper executable escaped its resource directory"
        );
        let digest = hex::encode(Sha256::digest(std::fs::read(&executable)?));
        ensure!(digest == manifest.sha256, "remote helper digest mismatch");

        Ok(Self {
            target,
            directory,
            executable,
            version: manifest.version,
            digest,
            size: manifest.size,
        })
    }

    pub fn target(&self) -> HelperTarget {
        self.target
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn size(&self) -> u64 {
        self.size
    }
}

#[cfg(windows)]
fn is_link(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_link(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

pub(crate) fn valid_version(version: &str) -> bool {
    let mut parts = version.splitn(2, '-');
    let core = parts.next().unwrap_or_default();
    let valid_core = core.split('.').count() == 3
        && core.split('.').all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        });
    let valid_suffix = parts.next().is_none_or(|suffix| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    });
    valid_core && valid_suffix
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn write_artifact(directory: &Path, bytes: &[u8]) -> Result<()> {
        let digest = hex::encode(Sha256::digest(bytes));
        std::fs::write(directory.join("bridge-remote"), bytes)?;
        std::fs::write(
            directory.join("bridge-remote.manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "formatVersion":1,
                "version":"0.1.0",
                "platform":"linux",
                "architecture":"x86_64",
                "executable":"bridge-remote",
                "sha256":digest,
                "size":bytes.len()
            }))?,
        )?;
        Ok(())
    }

    #[test]
    fn package_root_is_relative_to_the_executable_and_pins_the_helper_release() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (install, resources) = if cfg!(target_os = "macos") {
            let contents = root.path().join("Bridge.app/Contents");
            (contents.join("MacOS"), contents.join("Resources"))
        } else {
            (root.path().to_path_buf(), root.path().join("resources"))
        };
        std::fs::create_dir_all(&install)?;
        let executable = install.join("Codex Mobile Bridge.exe");
        let target = HelperTarget::packaged()?;
        let relative = Path::new("remote").join(target.resource_name());
        let misplaced = install.join(&relative);
        std::fs::create_dir_all(&misplaced)?;
        let helper = b"packaged helper";
        std::fs::write(misplaced.join("bridge-remote"), helper)?;
        let mut manifest = serde_json::json!({
            "formatVersion": 1,
            "version": env!("CARGO_PKG_VERSION"),
            "platform": target.platform(),
            "architecture": target.architecture(),
            "executable": "bridge-remote",
            "sha256": hex::encode(Sha256::digest(helper)),
            "size": helper.len()
        });
        let name = "bridge-remote.manifest.json";
        std::fs::write(misplaced.join(name), serde_json::to_vec(&manifest)?)?;
        assert!(HelperArtifact::for_package(&executable).is_err());
        let expected = resources.join(&relative);
        std::fs::create_dir_all(resources.join("remote"))?;
        std::fs::rename(misplaced, &expected)?;
        let verified = HelperArtifact::for_package(&executable)?;
        assert_eq!(verified.target(), target);
        assert_eq!(verified.directory(), expected.canonicalize()?);
        manifest["version"] = serde_json::json!("99.99.99");
        std::fs::write(expected.join(name), serde_json::to_vec(&manifest)?)?;
        assert!(HelperArtifact::for_package(&executable).is_err());
        Ok(())
    }

    #[test]
    fn manifest_matches_exactly_one_target() -> Result<()> {
        let targets = [
            HelperTarget::LinuxX64,
            HelperTarget::LinuxArm64,
            HelperTarget::MacosX64,
            HelperTarget::MacosArm64,
        ];
        let root = tempfile::tempdir()?;
        write_artifact(root.path(), b"helper")?;
        let manifest_path = root.path().join("bridge-remote.manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
        for target in targets {
            manifest["platform"] = target.platform().into();
            manifest["architecture"] = target.architecture().into();
            std::fs::write(&manifest_path, serde_json::to_vec(&manifest)?)?;
            for selected in targets {
                assert_eq!(
                    HelperArtifact::load(root.path(), selected).is_ok(),
                    target == selected
                );
            }
        }
        Ok(())
    }

    #[test]
    fn loads_only_a_bundled_helper_matching_its_manifest() -> Result<()> {
        let root = tempfile::tempdir()?;
        write_artifact(root.path(), b"synthetic-helper")?;
        let artifact = HelperArtifact::load_linux_x64(root.path())?;
        assert_eq!(artifact.version(), "0.1.0");
        assert_eq!(artifact.size(), 16);
        assert_eq!(
            artifact.executable(),
            root.path().join("bridge-remote").canonicalize()?
        );
        Ok(())
    }

    #[test]
    fn rejects_tampering_and_unexpected_manifest_shapes() -> Result<()> {
        let root = tempfile::tempdir()?;
        write_artifact(root.path(), b"synthetic-helper")?;
        std::fs::write(root.path().join("bridge-remote"), b"tampered-helper")?;
        assert!(HelperArtifact::load_linux_x64(root.path()).is_err());

        write_artifact(root.path(), b"synthetic-helper")?;
        let manifest_path = root.path().join("bridge-remote.manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
        manifest["unexpected"] = serde_json::json!(true);
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest)?)?;
        assert!(HelperArtifact::load_linux_x64(root.path()).is_err());
        Ok(())
    }

    #[test]
    fn rejects_unsafe_versions_and_platform_mismatches() -> Result<()> {
        for version in ["01.2.3", "0.1.0; touch /tmp/x", "0.1.0\n"] {
            assert!(!valid_version(version));
        }
        assert!(valid_version("0.1.0"));
        assert!(valid_version("0.1.0-preview.1"));

        let root = tempfile::tempdir()?;
        write_artifact(root.path(), b"synthetic-helper")?;
        let manifest_path = root.path().join("bridge-remote.manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
        manifest["platform"] = serde_json::json!("windows");
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest)?)?;
        assert!(HelperArtifact::load_linux_x64(root.path()).is_err());

        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_resource_directories() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        std::fs::create_dir(&target)?;
        write_artifact(&target, b"synthetic-helper")?;
        let linked = root.path().join("linked");
        std::os::unix::fs::symlink(&target, &linked)?;
        assert!(HelperArtifact::load_linux_x64(linked).is_err());
        Ok(())
    }
}
