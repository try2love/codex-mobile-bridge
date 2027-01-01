use crate::credential_vault::{Root, Vault, read_bytes};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, path::Path};
use zeroize::{Zeroize, Zeroizing};

const LIMIT: usize = 64 * 1024;

pub(crate) fn migration_required(root: &Path, id: &str) -> Result<bool> {
    let root = Root::capture(root, false)?;
    let Some(index) = read_bytes(&root, "cloud-vault.json", LIMIT)? else {
        return Ok(true);
    };
    let index: BTreeMap<String, String> = serde_json::from_slice(&index.bytes)?;
    ensure!(index.values().all(|value| value == "gateway-v1"));
    Ok(!index.contains_key(id))
}

struct Secrets(BTreeMap<String, String>);

impl Drop for Secrets {
    fn drop(&mut self) {
        for value in self.0.values_mut() {
            value.zeroize();
        }
    }
}

fn access(root: &Path, id: &str, replacement: Option<(&str, &str)>) -> Result<Zeroizing<String>> {
    ensure!(!migration_required(root, id)?, "请先迁移云账号登录");
    let profile = Root::capture(root, false)?;
    let vault = Vault::capture(&profile)?;
    let directory = Root::capture(&root.join(".credential-vault"), true)?;
    let current = read_bytes(&directory, "cloud.enc", LIMIT + 32)?.context("缺少云账号凭据")?;
    let plaintext = vault.open("cloud", &current.bytes)?;
    let mut secrets = Secrets(serde_json::from_slice(&plaintext)?);
    let value = secrets.0.get_mut(id).context("未找到此云账号的凭据")?;
    if let Some((previous, next)) = replacement {
        ensure!(value == previous, "云账号凭据已变化");
        value.zeroize();
        value.push_str(next);
        let bytes = Zeroizing::new(serde_json::to_vec(&secrets.0)?);
        let (ciphertext, bound) = vault.seal("cloud", &bytes, false)?;
        bound.verify()?;
        directory.verify()?;
        let check = read_bytes(&directory, "cloud.enc", LIMIT + 32)?.context("云账号凭据已删除")?;
        ensure!(check.image == current.image, "云账号凭据已变化");
        crate::profile::replace(&directory.path.join("cloud.enc"), &ciphertext)?;
        directory.sync()?;
    }
    vault.verify()?;
    Ok(Zeroizing::new(
        secrets.0.remove(id).context("未找到此云账号的凭据")?,
    ))
}

pub(super) fn read(root: &Path, id: &str) -> Result<Zeroizing<String>> {
    access(root, id, None)
}

pub(super) fn replace(root: &Path, id: &str, previous: &str, next: &str) -> Result<()> {
    access(root, id, Some((previous, next)))?;
    ensure!(read(root, id)?.as_str() == next, "云账号登录续期未确认");
    Ok(())
}
