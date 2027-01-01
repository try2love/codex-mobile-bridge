use super::{AccountStore, directory_identity, registry, verify_directory};
use crate::registration_file::{read_registration_file, verify_directory_after_write};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WebAccess {
    pub allowed: bool,
    pub revision: u64,
}

fn records(root: &Path) -> Result<BTreeMap<String, WebAccess>> {
    let bytes = read_registration_file(&root.join("cloud-web-access.json"), 1024 * 1024)?;
    let data: BTreeMap<String, WebAccess> = match bytes {
        Some(bytes) => serde_json::from_slice(&bytes)?,
        None => BTreeMap::new(),
    };
    ensure!(
        data.values().all(|value| value.revision < (1_u64 << 53)),
        "网页许可修订无效"
    );
    Ok(data)
}

pub(super) fn state(root: &Path, id: &str, gateway: &str) -> Result<WebAccess> {
    Ok(records(root)?
        .get(&format!("{id}:{gateway}"))
        .copied()
        .unwrap_or_default())
}

pub fn web_access(root: &Path, id: &str, generation: u64) -> Result<WebAccess> {
    let identity = directory_identity(root)?.context("云账号目录已变化")?;
    let (data, _) = registry(root)?;
    let profile = data.profiles.get(id).context("云账号已变化")?;
    ensure!(
        profile.connection_generation == generation && !profile.enrollment_pending,
        "云账号连接已变化"
    );
    let result = state(root, id, &profile.config.gateway_id)?;
    verify_directory(root, identity)?;
    Ok(result)
}

impl AccountStore {
    pub fn set_web_access(
        &self,
        id: &str,
        generation: u64,
        expected: u64,
        allowed: bool,
    ) -> Result<WebAccess> {
        let profile = self.profile(id, generation)?;
        ensure!(!profile.enrollment_pending, "请先完成云账号登录");
        let identity = verify_directory_after_write(&self.root, self.identity)?;
        let mut data = records(&self.root)?;
        let key = format!("{id}:{}", profile.config.gateway_id);
        let previous = data.get(&key).copied().unwrap_or_default();
        ensure!(
            previous.revision == expected && expected < (1_u64 << 53) - 1,
            "网页许可已变化，请刷新"
        );
        let next = WebAccess {
            allowed,
            revision: expected + 1,
        };
        data.insert(key, next);
        let bytes = serde_json::to_vec_pretty(&data)?;
        ensure!(bytes.len() <= 1024 * 1024, "网页许可文件超过上限");
        crate::replace(&self.root.join("cloud-web-access.json"), &bytes)?;
        verify_directory_after_write(&self.root, identity)?;
        ensure!(
            state(&self.root, id, &profile.config.gateway_id)? == next,
            "网页许可保存未确认"
        );
        Ok(next)
    }
}
