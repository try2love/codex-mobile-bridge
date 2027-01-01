//! The desktop shares Codex targets with the existing HostId resolver. Claude
//! registrations have their own namespace and cannot enter the Codex router.
use crate::{
    Directory, WslTarget, WslTargetRegistry, read_legacy_wsl_targets,
    registration_file::read_named_entries,
    wsl_targets::{MAX_FILE_LENGTH, persist_registry, profile_id, validate_label},
};
use anyhow::{Result, ensure};
use bridge_domain::WslProvider;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

const CLAUDE_FILE: &str = "claude-wsl-entries.json";
const MAX_CLAUDE: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WslProfile {
    pub id: String,
    pub distribution: String,
    pub user: String,
    pub config_dir: String,
    pub label: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl WslProfile {
    pub fn new(
        provider: WslProvider,
        distribution: &str,
        user: &str,
        home: &str,
        label: &str,
    ) -> Result<Self> {
        ensure!(!label.chars().any(char::is_control), "WSL 接入名称无效");
        validate_label(label.trim())?;
        Ok(Self {
            id: profile_id(provider, distribution, user, home)?,
            distribution: distribution.into(),
            user: user.into(),
            config_dir: home.into(),
            label: label.trim().into(),
            enabled: true,
        })
    }

    fn validate(&self, provider: WslProvider) -> Result<()> {
        validate_label(&self.label)?;
        ensure!(
            self.id == profile_id(provider, &self.distribution, &self.user, &self.config_dir)?,
            "WSL 入口身份不匹配"
        );
        Ok(())
    }
}

impl From<WslTarget> for WslProfile {
    fn from(target: WslTarget) -> Self {
        Self {
            id: target.id,
            distribution: target.distribution,
            user: target.user,
            config_dir: target.codex_home,
            label: target.label,
            enabled: target.enabled,
        }
    }
}

fn claude_entries(root: &Path) -> Result<Vec<WslProfile>> {
    let entries = read_named_entries::<WslProfile>(root, CLAUDE_FILE, MAX_FILE_LENGTH)?;
    ensure!(entries.len() <= MAX_CLAUDE, "WSL Claude Code 入口超过上限");
    let mut ids = HashSet::new();
    for row in &entries {
        row.validate(WslProvider::Claude)?;
        ensure!(ids.insert(&row.id), "WSL Claude Code 入口重复");
    }
    Ok(entries)
}

impl Directory {
    pub fn wsl_profiles(&self, provider: WslProvider) -> Result<Vec<WslProfile>> {
        match provider {
            WslProvider::Codex => Ok(WslTargetRegistry::open(self)?
                .list()?
                .into_iter()
                .map(WslProfile::from)
                .collect()),
            WslProvider::Claude => claude_entries(self.root()),
        }
    }

    pub fn add_wsl_profile(
        &self,
        provider: WslProvider,
        profile: WslProfile,
        legacy: Option<&Path>,
        check_local_claims: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        profile.validate(provider)?;
        ensure!(profile.enabled, "手动登记目标状态无效");
        let _lock = self.lock()?;
        check_local_claims()?;
        if let Some(old) = legacy {
            let duplicate = match provider {
                WslProvider::Codex => read_legacy_wsl_targets(&old.join("codex-entries"))?
                    .iter()
                    .any(|row| row.id == profile.id),
                WslProvider::Claude => claude_entries(&old.join("desktop-sessions"))?
                    .iter()
                    .any(|row| row.id == profile.id),
            };
            ensure!(!duplicate, "旧版已有此 WSL 入口，请核对原登记");
        }
        match provider {
            WslProvider::Codex => {
                let registry = WslTargetRegistry::open(self)?;
                ensure!(
                    !registry.list()?.iter().any(|row| row.id == profile.id),
                    "此 WSL 配置目录已登记，请使用已有入口"
                );
                registry.register(
                    &profile.distribution,
                    &profile.user,
                    &profile.config_dir,
                    &profile.label,
                )?;
            }
            WslProvider::Claude => {
                let mut entries = claude_entries(self.root())?;
                ensure!(
                    !entries.iter().any(|row| row.id == profile.id),
                    "此 WSL 配置目录已登记，请使用已有入口"
                );
                ensure!(
                    entries.len() < MAX_CLAUDE,
                    "最多登记 16 个 WSL Claude Code 入口"
                );
                entries.push(profile);
                let bytes =
                    serde_json::to_vec(&serde_json::json!({"version":1,"entries":entries}))?;
                persist_registry(&self.root().join(CLAUDE_FILE), &bytes)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn both_families_reopen_and_reject_duplicate_disabled_or_uncommitted_changes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("rust");
        let directory = Directory::open(root.clone())?;
        for provider in [WslProvider::Codex, WslProvider::Claude] {
            let profile = WslProfile::new(
                provider,
                "Ubuntu 龍",
                "álïce",
                "/home/álïce/.codex",
                " Work ",
            )?;
            assert!(profile.id.ends_with(":c0c0fb09895bc81104acf9640f5a2c28"));
            let save = || directory.add_wsl_profile(provider, profile.clone(), None, || Ok(()));
            let lock = directory.lock()?;
            assert!(save().is_err());
            drop(lock);
            assert!(
                directory
                    .add_wsl_profile(provider, profile.clone(), None, || anyhow::bail!(
                        "conflict"
                    ))
                    .is_err()
            );
            assert!(directory.wsl_profiles(provider)?.is_empty());
            save()?;
            assert_eq!(
                Directory::open(&root)?.wsl_profiles(provider)?,
                std::slice::from_ref(&profile)
            );
            let path = match provider {
                WslProvider::Codex => {
                    WslTargetRegistry::open(&directory)?.set_enabled(&profile.id, false)?;
                    root.join("wsl-targets.json")
                }
                WslProvider::Claude => {
                    let mut disabled = profile.clone();
                    disabled.enabled = false;
                    let path = root.join(CLAUDE_FILE);
                    fs::write(
                        &path,
                        serde_json::json!({"version":1,"entries":[disabled]}).to_string(),
                    )?;
                    path
                }
            };
            let bytes = fs::read(&path)?;
            assert!(save().is_err());
            assert_eq!(fs::read(&path)?, bytes);
            assert!(!directory.wsl_profiles(provider)?[0].enabled);
        }
        assert_eq!(WslTargetRegistry::open(&directory)?.list()?.len(), 1);
        Ok(())
    }
}
