//! Accept only the exact Windows releases verified by
//! scripts/verify-rust-windows-history.cjs. Never run its updater or uninstaller.
use super::{Build, CHANGED, Registration, UNINSTALLER};
use anyhow::{Context, Result, ensure};
use bridge_platform::verified_path::{
    directory_identity, file_identity, is_reparse, read_verified_file,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

pub(super) const GATEWAY: &str = "resources/gateway/codex-mobile-gateway.exe";

struct PublishedBuild {
    version: &'static str,
    tree: &'static str,
    uninstaller: &'static str,
}

const PUBLISHED: [PublishedBuild; 2] = [
    PublishedBuild {
        version: "2.2.2",
        tree: "51a2c21ad085a944dfdb530ad347ffeae587b9a9c0c113e5818c23f2dcbe2e09",
        uninstaller: "800aa54a34b2938afc8d2ae09bf46b8704a2029d46bd6c2cb74fd1b8d2575a78",
    },
    PublishedBuild {
        version: "2.2.3",
        tree: "3a05121e69c68b139746a52e3248fc3a65f2702d98eedef7623e2952bb4858e6",
        uninstaller: "3ba00cff6465e07529e1bd2dfe9069a533bb72259ffb61e2682b722cc350abd6",
    },
];

pub(super) fn original(build: &Build) -> bool {
    PUBLISHED.iter().any(|published| {
        build.version == published.version && build.uninstaller == published.uninstaller
    })
}

pub(super) fn baseline(registration: &Registration) -> Result<Build> {
    ensure!(registration.receipt.is_none(), "当前版本不支持从旧安装迁移");
    inspect(&registration.directory, &registration.version)
}

pub(super) fn inspect(root: &Path, version: &str) -> Result<Build> {
    let published = PUBLISHED
        .iter()
        .find(|build| build.version == version)
        .context("当前版本不支持从旧安装迁移")?;
    let identity = directory_identity(root)?;
    let mut entries = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    let mut remaining = 1024_u64 * 1024 * 1024;
    while let Some(parent) = pending.pop() {
        let parent_id = directory_identity(&parent)?;
        for entry in fs::read_dir(&parent)? {
            let path = entry?.path();
            let relative = path.strip_prefix(root)?;
            ensure!(
                relative.components().count() <= 24 && entries.len() < 4096,
                CHANGED
            );
            let name = relative.to_str().context(CHANGED)?.replace('\\', "/");
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(!is_reparse(&metadata), CHANGED);
            let digest = if metadata.is_dir() {
                pending.push(path);
                None
            } else {
                ensure!(
                    metadata.is_file() && metadata.len() <= 256 * 1024 * 1024,
                    CHANGED
                );
                ensure!(file_identity(&path, &metadata)?.links == 1, CHANGED);
                remaining = remaining.checked_sub(metadata.len()).context(CHANGED)?;
                let bytes =
                    read_verified_file(&path, Some(&parent_id), metadata.len(), "旧版程序文件")?
                        .context(CHANGED)?;
                ensure!(bytes.len() as u64 == metadata.len(), CHANGED);
                Some(hex::encode(Sha256::digest(bytes)))
            };
            ensure!(entries.insert(name, digest).is_none(), CHANGED);
        }
        ensure!(directory_identity(&parent)? == parent_id, CHANGED);
    }
    let uninstaller = entries.remove(UNINSTALLER).flatten().context(CHANGED)?;
    ensure!(uninstaller == published.uninstaller, CHANGED);
    // Chromium may create a log after installation. Keep its exact digest
    // in the receipt, but never treat a directory or link as that log.
    let log = entries
        .remove("debug.log")
        .map(|value| value.context(CHANGED))
        .transpose()?;
    let mut hash = Sha256::new();
    for (name, digest) in entries {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(digest.unwrap_or_default().as_bytes());
        hash.update([0]);
    }
    let tree = hex::encode(hash.finalize());
    ensure!(
        tree == published.tree && directory_identity(root)? == identity,
        CHANGED
    );
    let payload = match log {
        Some(log) => hex::encode(Sha256::digest(format!("{tree}\0debug.log\0{log}"))),
        None => tree,
    };
    Ok(Build {
        version: published.version.to_owned(),
        payload,
        uninstaller,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_setup::{EXECUTABLE, require_stopped};
    use std::process::{Command, Stdio};

    #[test]
    fn verify_deep_files_after_the_backup_name_extends_the_path() {
        let directory = tempfile::tempdir().unwrap();
        let install = directory.path().join("app");
        let mut relative = std::path::PathBuf::new();
        while install.join(&relative).as_os_str().len() < 234 {
            relative.push("dependency");
        }
        fs::create_dir_all(install.join(&relative)).unwrap();
        fs::write(install.join(&relative).join("LICENSE"), b"original").unwrap();
        let backup = super::super::slot_path(&install, uuid::Uuid::new_v4());
        fs::rename(&install, &backup).unwrap();
        let nested = backup.join(&relative);
        assert!(nested.as_os_str().len() > 260);
        let identity = directory_identity(&nested).unwrap();
        let verified = read_verified_file(&nested.join("LICENSE"), Some(&identity), 8, "test")
            .unwrap()
            .unwrap();
        assert_eq!(verified, b"original");
    }

    #[test]
    fn fixture_process() {
        if std::env::var_os("CMB_SETUP_FIXTURE_CHILD").is_some() {
            std::io::stdin().read_line(&mut String::new()).unwrap();
        }
    }

    #[test]
    fn both_original_processes_must_exit_before_exchange() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let build = Build {
            version: PUBLISHED[1].version.into(),
            payload: PUBLISHED[1].tree.into(),
            uninstaller: PUBLISHED[1].uninstaller.into(),
        };
        fs::create_dir_all(root.join(GATEWAY).parent().unwrap()).unwrap();
        for image in [EXECUTABLE, GATEWAY] {
            fs::copy(std::env::current_exe().unwrap(), root.join(image)).unwrap();
        }
        require_stopped(&build, root).unwrap();
        for (image, expected) in [
            (EXECUTABLE, "请先退出桌面应用"),
            (GATEWAY, "请先停止旧版网关"),
        ] {
            let mut child = Command::new(root.join(image))
                .args(["--exact", "windows_setup::legacy::tests::fixture_process"])
                .env("CMB_SETUP_FIXTURE_CHILD", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let result = require_stopped(&build, root);
            assert!(child.try_wait().unwrap().is_none());
            drop(child.stdin.take());
            assert!(child.wait().unwrap().success());
            assert_eq!(result.unwrap_err().to_string(), expected);
            require_stopped(&build, root).unwrap();
        }
    }
}
