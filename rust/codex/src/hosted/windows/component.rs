//! Only the same-version component shipped beside this Desktop may be installed.
use super::COMPONENT_PROTOCOL;
use anyhow::{Context, Result, ensure};
use bridge_platform::{pin_hosted_image, verified_path};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const RESOURCE: &str = "resources/codex/bridge-codex-hosted-windows-x64";
const EXECUTABLE: &str = "bridge-codex-hosted.exe";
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

/// Retains the read-only image handle until preparation has copied and hashed it.
pub struct HostedComponent {
    path: PathBuf,
    digest: String,
    _image: File,
}

impl HostedComponent {
    pub fn for_desktop(consumer: &Path) -> Result<Self> {
        let _consumer = pin_hosted_image(consumer)?;
        let consumer = consumer.canonicalize()?;
        let root = consumer.parent().context(INVALID)?.join(RESOURCE);
        Self::read(&root).context(INVALID)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    fn read(root: &Path) -> Result<Self> {
        let identity = verified_path::directory_identity(root)?;
        let bytes = verified_path::read_verified_file(
            &root.join("bridge-codex-hosted.manifest.json"),
            None,
            16 * 1024,
            "Rust 原生连接组件清单",
        )?
        .context(INVALID)?;
        let manifest: Manifest = serde_json::from_slice(&bytes).context(INVALID)?;
        ensure!(
            manifest.format_version == 1
                && manifest.version == env!("CARGO_PKG_VERSION")
                && manifest.protocol == COMPONENT_PROTOCOL
                && manifest.platform == "windows"
                && manifest.architecture == "x86_64"
                && manifest.executable == EXECUTABLE
                && (88..=LIMIT).contains(&manifest.size)
                && manifest.sha256.len() == 64
                && manifest
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            INVALID
        );
        let path = root.join(EXECUTABLE);
        let mut image = pin_hosted_image(&path)?;
        let metadata = image.metadata()?;
        ensure!(
            metadata.len() == manifest.size
                && bridge_platform::opened_file_path(&image)?
                    == root.canonicalize()?.join(EXECUTABLE)
                && verified_path::file_identity_from_handle(&image, &metadata)?.links == 1,
            INVALID
        );
        let mut bytes = Vec::new();
        image.by_ref().take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == manifest.size
                && format!("{:x}", Sha256::digest(&bytes)) == manifest.sha256
                && x64_image(&bytes),
            INVALID
        );
        ensure!(
            verified_path::directory_identity(root)? == identity,
            INVALID
        );
        Ok(Self {
            path: path.canonicalize()?,
            digest: manifest.sha256,
            _image: image,
        })
    }
}

fn x64_image(bytes: &[u8]) -> bool {
    if bytes.len() < 88 || &bytes[..2] != b"MZ" {
        return false;
    }
    let offset = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
    offset >= 64
        && bytes
            .get(offset..offset.saturating_add(6))
            .is_some_and(|header| &header[..4] == b"PE\0\0" && header[4..6] == [0x64, 0x86])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    fn fixture(root: &Path) -> Result<Value> {
        fs::create_dir_all(root)?;
        let mut image = vec![0; 96];
        image[..2].copy_from_slice(b"MZ");
        image[60..64].copy_from_slice(&64_u32.to_le_bytes());
        image[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        fs::write(root.join(EXECUTABLE), &image)?;
        Ok(json!({
            "formatVersion":1, "version":env!("CARGO_PKG_VERSION"),
            "protocol":COMPONENT_PROTOCOL, "platform":"windows",
            "architecture":"x86_64", "executable":EXECUTABLE,
            "sha256":format!("{:x}",Sha256::digest(&image)),
            "size":image.len()
        }))
    }

    fn save(root: &Path, value: &Value) -> Result<()> {
        fs::write(
            root.join("bridge-codex-hosted.manifest.json"),
            serde_json::to_vec(value)?,
        )?;
        Ok(())
    }

    #[test]
    fn shipped_component_is_pinned_and_never_found_through_a_path_override() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join(RESOURCE);
        let manifest = fixture(&root)?;
        save(&root, &manifest)?;
        fs::copy(root.join(EXECUTABLE), temp.path().join("desktop.exe"))?;
        let component = HostedComponent::for_desktop(&temp.path().join("desktop.exe"))?;
        assert_eq!(component.path(), root.join(EXECUTABLE).canonicalize()?);
        assert!(fs::write(component.path(), b"changed").is_err());
        assert!(fs::rename(component.path(), root.join("moved.exe")).is_err());
        Ok(())
    }

    #[test]
    fn stale_protocol_version_architecture_path_and_unknown_fields_are_rejected() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let manifest = fixture(temp.path())?;
        for (field, replacement) in [
            ("formatVersion", json!(0)),
            ("version", json!("0.0.0")),
            ("protocol", json!("cmb-codex-hosted/0")),
            ("architecture", json!("aarch64")),
            ("platform", json!("linux")),
            ("executable", json!("../other.exe")),
            ("sha256", json!("0".repeat(64))),
            ("size", json!(97)),
            ("endpoint", json!("foreign")),
        ] {
            let mut value = manifest.clone();
            value[field] = replacement;
            save(temp.path(), &value)?;
            assert!(HostedComponent::read(temp.path()).is_err(), "{field}");
        }
        Ok(())
    }

    #[test]
    fn changed_binary_hardlinks_and_non_x64_images_are_rejected() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut manifest = fixture(temp.path())?;
        save(temp.path(), &manifest)?;
        let path = temp.path().join(EXECUTABLE);
        fs::hard_link(&path, temp.path().join("alias.exe"))?;
        assert!(HostedComponent::read(temp.path()).is_err());
        fs::remove_file(temp.path().join("alias.exe"))?;
        let bytes = vec![0; 96];
        fs::write(&path, &bytes)?;
        assert!(HostedComponent::read(temp.path()).is_err());
        manifest["sha256"] = json!(format!("{:x}", Sha256::digest(&bytes)));
        save(temp.path(), &manifest)?;
        assert!(HostedComponent::read(temp.path()).is_err());
        Ok(())
    }

    #[test]
    fn a_matching_image_outside_the_shipped_resource_is_not_an_allowed_component() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("component");
        let manifest = fixture(&root)?;
        save(&root, &manifest)?;
        let path = root.join(EXECUTABLE);
        let foreign = temp.path().join("foreign.exe");
        fs::rename(&path, &foreign)?;
        std::os::windows::fs::symlink_file(&foreign, &path)?;
        assert!(HostedComponent::read(&root).is_err());
        Ok(())
    }
}
