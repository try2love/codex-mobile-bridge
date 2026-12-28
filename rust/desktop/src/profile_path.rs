use anyhow::Result;
use bridge_storage::{Directory, legacy_data_dir_from_config_root, migrate_legacy_profile};
use std::path::{Path, PathBuf};

pub(crate) const PROFILE_NAMESPACE: &str = "org.codexmobilebridge.rust.preview";
const PROFILE_DIRECTORY: &str = "rust-gateway";

pub(crate) fn load_legacy_profile(
    directory: &Directory,
    config_root: &Path,
) -> Result<Option<PathBuf>> {
    let source = match legacy_data_dir_from_config_root(config_root) {
        Err(_) if directory.configured() => None,
        result => result?,
    };
    if let Some(path) = &source {
        migrate_legacy_profile(directory, path)?;
        // Older previews can have a profile without an appearance file.
        if let Err(error) = directory.import_desktop_theme(path) {
            eprintln!("无法导入旧桌面主题，将使用系统外观：{error}");
        }
    }
    Ok(source)
}

pub(crate) fn rust_profile_root(local_data_dir: &Path) -> PathBuf {
    local_data_dir
        .join(PROFILE_NAMESPACE)
        .join(PROFILE_DIRECTORY)
}

#[cfg(test)]
mod tests {
    use super::{PROFILE_NAMESPACE, rust_profile_root};
    use std::path::Path;

    #[test]
    fn profile_storage_identity_is_independent_of_the_tauri_bundle_identifier() {
        let local_data = Path::new("C:/Users/synthetic/AppData/Local");
        let root = rust_profile_root(local_data);
        assert_eq!(
            root,
            local_data.join(PROFILE_NAMESPACE).join("rust-gateway")
        );
        assert!(root.ends_with("org.codexmobilebridge.rust.preview/rust-gateway"));
    }
}
