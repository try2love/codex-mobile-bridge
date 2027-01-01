//! A Desktop installs only its same-version, same-platform packaged component.
use super::{COMPONENT_PROTOCOL, Image};
use anyhow::{Context, Result, ensure};
use bridge_platform::{codex_hosted_unix::files::pin_hosted_image, verified_path};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
const INVALID: &str = "Rust 原生连接组件缺失或版本、摘要不匹配，请重新安装当前版本";
const LIMIT: u64 = 128 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    format_version: u16,
    version: String,
    protocol: String,
    platform: String,
    architecture: String,
    executable: String,
    sha256: String,
    size: u64,
}
pub struct HostedComponent {
    path: PathBuf,
    digest: String,
    _image: File,
}
impl HostedComponent {
    pub fn for_desktop(consumer: &Path) -> Result<Self> {
        let _consumer = pin_hosted_image(consumer)?;
        let parent = consumer.parent().context(INVALID)?;
        #[cfg(target_os = "macos")]
        let resources = parent.parent().context(INVALID)?.join("Resources");
        #[cfg(target_os = "linux")]
        let resources = parent.join("resources");
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => anyhow::bail!(INVALID),
        };
        Self::read(&resources.join(format!(
            "codex/bridge-codex-hosted-{}-{arch}",
            std::env::consts::OS
        )))
    }
    fn read(root: &Path) -> Result<Self> {
        let before = verified_path::directory_identity(root)?;
        let bytes = verified_path::read_verified_file(
            &root.join("bridge-codex-hosted.manifest.json"),
            None,
            16 * 1024,
            INVALID,
        )?
        .context(INVALID)?;
        let m: Manifest = serde_json::from_slice(&bytes)?;
        ensure!(
            m.format_version == 1
                && m.version == env!("CARGO_PKG_VERSION")
                && m.protocol == COMPONENT_PROTOCOL
                && m.platform == std::env::consts::OS
                && m.architecture == std::env::consts::ARCH
                && m.executable == "bridge-codex-hosted"
                && (88..=LIMIT).contains(&m.size)
                && m.sha256.len() == 64
                && m.sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            INVALID
        );
        let path = root.join("bridge-codex-hosted").canonicalize()?;
        ensure!(
            path == root.canonicalize()?.join("bridge-codex-hosted"),
            INVALID
        );
        let (image, mut file) = Image::open(&path)?;
        ensure!(file.metadata()?.len() == m.size, INVALID);
        let mut bytes = Vec::new();
        file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == m.size
                && format!("{:x}", Sha256::digest(&bytes)) == m.sha256
                && native_image(&bytes),
            INVALID
        );
        image.pin()?;
        ensure!(verified_path::directory_identity(root)? == before, INVALID);
        Ok(Self {
            path,
            digest: m.sha256,
            _image: file,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
}
fn native_image(bytes: &[u8]) -> bool {
    #[cfg(target_os = "linux")]
    {
        let machine: &[u8] = if cfg!(target_arch = "x86_64") {
            &[62, 0]
        } else {
            &[183, 0]
        };
        bytes.len() >= 64 && bytes.starts_with(b"\x7fELF\x02\x01") && &bytes[18..20] == machine
    }
    #[cfg(target_os = "macos")]
    {
        let cpu = if cfg!(target_arch = "x86_64") {
            [7, 0, 0, 1]
        } else {
            [12, 0, 0, 1]
        };
        bytes.len() >= 32 && bytes[..4] == [0xcf, 0xfa, 0xed, 0xfe] && bytes[4..8] == cpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn component_rejects_stale_manifests_changed_images_and_linked_executables() -> Result<()> {
        let temp = tempfile::tempdir_in("/tmp")?;
        let root = temp.path().canonicalize()?;
        let path = root.join("bridge-codex-hosted");
        let mut bytes = vec![0u8; 96];
        #[cfg(target_os = "linux")]
        {
            bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
            bytes[18..20].copy_from_slice(if cfg!(target_arch = "x86_64") {
                &[62, 0]
            } else {
                &[183, 0]
            });
        }
        #[cfg(target_os = "macos")]
        {
            bytes[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
            bytes[4..8].copy_from_slice(if cfg!(target_arch = "x86_64") {
                &[7, 0, 0, 1]
            } else {
                &[12, 0, 0, 1]
            });
        }
        fs::write(&path, &bytes)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        let manifest = json!({"formatVersion":1,"version":env!("CARGO_PKG_VERSION"),"protocol":COMPONENT_PROTOCOL,"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,"executable":"bridge-codex-hosted","sha256":format!("{:x}", Sha256::digest(&bytes)),"size":bytes.len()});
        let save = |value: &Value| -> Result<()> {
            fs::write(
                root.join("bridge-codex-hosted.manifest.json"),
                serde_json::to_vec(value)?,
            )?;
            Ok(())
        };
        save(&manifest)?;
        assert!(HostedComponent::read(&root).is_ok());
        for (field, value) in [
            ("version", json!("0.0.0")),
            ("platform", json!("foreign")),
            ("protocol", json!("old")),
            ("size", json!(97)),
            ("sha256", json!("0".repeat(64))),
            ("executable", json!("../other")),
            ("endpoint", json!("foreign")),
        ] {
            let mut invalid = manifest.clone();
            invalid[field] = value;
            save(&invalid)?;
            assert!(HostedComponent::read(&root).is_err(), "{field}");
        }
        save(&manifest)?;
        fs::hard_link(&path, root.join("alias"))?;
        assert!(HostedComponent::read(&root).is_err());
        fs::remove_file(root.join("alias"))?;
        fs::rename(&path, root.join("moved"))?;
        std::os::unix::fs::symlink(root.join("moved"), &path)?;
        assert!(HostedComponent::read(&root).is_err());
        Ok(())
    }
}
