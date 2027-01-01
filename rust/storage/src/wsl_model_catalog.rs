use crate::{Directory, profile::replace, registration_file::read_registration_file};
use anyhow::{Context, Result, ensure};
use bridge_domain::Model;
use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "wsl-model-catalog.json";
const CLAUDE_FILE: &str = "claude-desktop-model-catalog.json";
const LIMIT: u64 = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 128;
const MAX_MODELS: usize = 10_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelCatalogRecord {
    pub identity: String,
    pub updated_at: u64,
    pub models: Vec<Model>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Store {
    version: u16,
    records: Vec<ModelCatalogRecord>,
}

fn valid_identity(identity: &str) -> bool {
    identity.len() == 64 && identity.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn read_file(path: &Path) -> Result<Store> {
    let bytes = read_registration_file(path, LIMIT)?.context("模型目录缓存不存在")?;
    let store: Store = serde_json::from_slice(&bytes).context("模型目录缓存格式无效")?;
    ensure!(store.version == 1 && store.records.len() <= MAX_RECORDS);
    let mut identities = std::collections::HashSet::new();
    for row in &store.records {
        ensure!(valid_identity(&row.identity) && row.models.len() <= MAX_MODELS);
        ensure!(identities.insert(&row.identity), "模型目录缓存身份重复");
    }
    Ok(store)
}

impl Directory {
    pub fn read_wsl_model_catalog(&self, identity: &str) -> Result<Option<ModelCatalogRecord>> {
        self.read_catalog(FILE, identity)
    }

    pub fn read_claude_model_catalog(&self, identity: &str) -> Result<Option<ModelCatalogRecord>> {
        self.read_catalog(CLAUDE_FILE, identity)
    }

    fn read_catalog(&self, file: &str, identity: &str) -> Result<Option<ModelCatalogRecord>> {
        ensure!(valid_identity(identity), "模型目录缓存身份无效");
        let path = self.root().join(file);
        if path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        let store = read_file(&path)?;
        Ok(store
            .records
            .into_iter()
            .find(|row| row.identity == identity))
    }

    pub fn save_wsl_model_catalog(&self, record: ModelCatalogRecord) -> Result<()> {
        self.save_catalog(FILE, record)
    }

    pub fn save_claude_model_catalog(&self, record: ModelCatalogRecord) -> Result<()> {
        self.save_catalog(CLAUDE_FILE, record)
    }

    fn save_catalog(&self, file: &str, record: ModelCatalogRecord) -> Result<()> {
        ensure!(valid_identity(&record.identity) && record.models.len() <= MAX_MODELS);
        let path = self.root().join(file);
        let _lock = self.lock()?;
        let mut store = if path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            Store {
                version: 1,
                records: Vec::new(),
            }
        } else {
            read_file(&path)?
        };
        if store
            .records
            .iter()
            .any(|row| row.identity == record.identity && row.updated_at > record.updated_at)
        {
            return Ok(());
        }
        store.records.retain(|row| row.identity != record.identity);
        store.records.push(record);
        store.records.sort_by_key(|row| row.updated_at);
        if store.records.len() > MAX_RECORDS {
            store.records.remove(0);
        }
        let mut bytes = serde_json::to_vec(&store)?;
        while bytes.len() as u64 > LIMIT && store.records.len() > 1 {
            store.records.remove(0);
            bytes = serde_json::to_vec(&store)?;
        }
        ensure!(bytes.len() as u64 <= LIMIT, "模型目录缓存超过安全上限");
        replace(&path, &bytes).context("无法保存模型目录缓存")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WslModelCatalogRecord;
    use std::fs;

    fn model(id: &str) -> Model {
        Model {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            efforts: Vec::new(),
            default_effort: None,
            is_default: false,
            fast_tier: None,
            default_service_tier: None,
        }
    }

    #[test]
    fn newest_record_survives_eviction_and_late_results() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        for index in 0..=MAX_RECORDS {
            directory.save_wsl_model_catalog(WslModelCatalogRecord {
                identity: format!("{index:064x}"),
                updated_at: 100 + index as u64,
                models: vec![model("new")],
            })?;
        }
        let last = format!("{MAX_RECORDS:064x}");
        directory.save_wsl_model_catalog(WslModelCatalogRecord {
            identity: last.clone(),
            updated_at: 10,
            models: vec![model("late")],
        })?;
        assert!(directory.read_wsl_model_catalog(&"0".repeat(64))?.is_none());
        assert_eq!(
            directory.read_wsl_model_catalog(&last)?.unwrap().models[0].id,
            "new"
        );
        Ok(())
    }

    #[test]
    fn model_cache_isolated_by_identity_replaces_one_record_and_rejects_links() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let key = "a".repeat(64);
        directory.save_wsl_model_catalog(WslModelCatalogRecord {
            identity: key.clone(),
            updated_at: 10,
            models: vec![model("first")],
        })?;
        assert_eq!(
            directory.read_wsl_model_catalog(&key)?.unwrap().models[0].id,
            "first"
        );
        directory.save_wsl_model_catalog(WslModelCatalogRecord {
            identity: key.clone(),
            updated_at: 11,
            models: vec![model("second")],
        })?;
        assert_eq!(
            directory.read_wsl_model_catalog(&key)?.unwrap().models[0].id,
            "second"
        );
        assert!(directory.read_wsl_model_catalog(&"b".repeat(64))?.is_none());
        assert!(directory.read_wsl_model_catalog("invalid").is_err());
        let path = directory.root().join(FILE);
        fs::remove_file(&path)?;
        let outside = root.path().join("outside");
        fs::write(&outside, br#"{"version":1,"records":[]}"#)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &path)?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&outside, &path)?;
        assert!(directory.read_wsl_model_catalog(&key).is_err());
        assert_eq!(fs::read(outside)?, br#"{"version":1,"records":[]}"#);
        Ok(())
    }
}
