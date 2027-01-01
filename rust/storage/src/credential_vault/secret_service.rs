//! Only the key identifier is published alongside the encrypted login.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::{Command, Stdio},
};
use zeroize::Zeroizing;

fn command(profile: &Path, id: &[u8], action: &str) -> Command {
    let scope = hex::encode(Sha256::digest(profile.as_os_str().as_bytes()));
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.args(["--kill-after=1", "10", "/usr/bin/secret-tool", action])
        .env("SECRET_BACKEND", "service")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if action == "store" {
        cmd.arg("--label=Codex Mobile Bridge (ZCode)");
    }
    cmd.args([
        "application",
        "codex-mobile-bridge",
        "zcode-profile",
        &scope,
        "key-id",
        &hex::encode(id),
    ]);
    cmd
}

pub(super) fn lookup(profile: &Path, id: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut child = command(profile, id, "lookup")
        .stdout(Stdio::piped())
        .spawn()
        .context("无法启动系统密钥环读取")?;
    let mut encoded = Zeroizing::new(Vec::with_capacity(65));
    let read = child
        .stdout
        .take()
        .context("无法读取密钥环输出")?
        .take(65)
        .read_to_end(&mut encoded);
    let status = child.wait()?;
    ensure!(
        status.success() && read? == 64,
        "无法读取 ZCode 密钥，请解锁系统密钥环"
    );
    let mut key = Zeroizing::new(vec![0; 32]);
    hex::decode_to_slice(&encoded[..], &mut key).context("密钥环记录格式无效")?;
    ensure!(Sha256::digest(&key)[..] == *id, "ZCode 密钥环记录已变化");
    Ok(key)
}

pub(super) fn store(profile: &Path, key: &[u8; 32]) -> Result<[u8; 32]> {
    let id: [u8; 32] = Sha256::digest(key).into();
    let encoded = Zeroizing::new(hex::encode(key));
    let mut child = command(profile, &id, "store")
        .stdin(Stdio::piped())
        .spawn()
        .context("无法启动系统密钥环写入")?;
    let write = child
        .stdin
        .take()
        .context("无法连接密钥环输入")?
        .write_all(encoded.as_bytes());
    let status = child.wait()?;
    write?;
    ensure!(status.success(), "请安装 libsecret-tools 并解锁系统密钥环");
    ensure!(lookup(profile, &id)?.as_slice() == key, "密钥环回读不匹配");
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an isolated Secret Service session"]
    fn key_is_bound_to_the_profile_and_missing_keys_are_not_created() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = crate::zcode_login_path(root.path());
        crate::save_zcode_login(&path, "fixture.jwt", "zai", "Fixture")?;
        let guard = crate::ZcodeLoginWriteGuard::capture(&path)?;
        let id = std::fs::read(
            root.path()
                .join(".credential-vault")
                .join(crate::credential_vault::KEY_FILE),
        )?;
        assert!(!root.path().join(".credential-vault/key").exists());
        guard.verify_current(&path)?;
        assert!(lookup(&root.path().join("other"), &id).is_err());
        assert!(command(root.path(), &id, "clear").status()?.success());
        let original = std::fs::read(&path)?;
        assert!(guard.verify_current(&path).is_err());
        assert!(crate::read_zcode_login_status(&path).is_err());
        assert!(crate::save_zcode_login(&path, "other.jwt", "zai", "Other").is_err());
        assert_eq!(std::fs::read(&path)?, original);
        assert!(lookup(root.path(), &id).is_err());
        Ok(())
    }
}
