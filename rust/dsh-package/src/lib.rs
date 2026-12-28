//! Distributable DSH plugin. Both entry points publish identical build-time bytes.
use anyhow::{Result, ensure};
use same_file::Handle;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};
use tempfile::NamedTempFile;

pub const PACKAGE: &str = "dsh-codex-mobile-bridge";
pub const LEGACY_SOURCES: [(&str, &[u8]); 4] = [
    (
        "host.mjs",
        include_bytes!("../../../bridge/clients/deepseek/host.mjs"),
    ),
    (
        "index.mjs",
        include_bytes!("../../../bridge/clients/deepseek/plugin/index.mjs"),
    ),
    (
        "package.json",
        include_bytes!("../../../bridge/clients/deepseek/plugin/package.json"),
    ),
    (
        "cordis.patch.yml",
        include_bytes!("../../../bridge/clients/deepseek/plugin/cordis.patch.yml"),
    ),
];
const ZIP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/plugin.zip"));
const TGZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/plugin.tgz"));

fn stage(directory: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut temp = NamedTempFile::new_in(directory)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

pub fn export(directory: &Path) -> Result<Value> {
    ensure!(
        directory.is_absolute() && directory.symlink_metadata()?.is_dir(),
        "请选择插件包保存目录"
    );
    let directory_handle = Handle::from_path(directory)?;
    let base = format!("{PACKAGE}-{}", env!("DSH_PLUGIN_VERSION"));
    let zip_path = directory.join(format!("{base}.zip"));
    let tar_path = directory.join(format!("{base}.tgz"));
    for path in [&zip_path, &tar_path] {
        ensure!(
            !path.try_exists()? && !path.is_symlink(),
            "插件包已存在，请选择其他目录"
        );
    }
    let zip = stage(directory, ZIP)?;
    let tar = stage(directory, TGZ)?;
    ensure!(
        directory_handle == Handle::from_path(directory)?,
        "插件包保存目录已变化"
    );
    let original = Handle::from_file(zip.as_file().try_clone()?)?;
    zip.persist_noclobber(&zip_path)?;
    if let Err(error) = tar.persist_noclobber(&tar_path) {
        // A concurrent export may have won the second name. Never remove its file.
        if directory_handle == Handle::from_path(directory)?
            && zip_path.symlink_metadata()?.is_file()
            && Handle::from_path(&zip_path)? == original
        {
            fs::remove_file(&zip_path)?;
        }
        return Err(error.into());
    }
    Ok(json!({
        "path": zip_path, "sha256": hex::encode(Sha256::digest(ZIP)),
        "tarPath": tar_path, "tarSha256": hex::encode(Sha256::digest(TGZ)),
    }))
}
