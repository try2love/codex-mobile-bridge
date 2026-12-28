use crate::{
    Directory,
    profile::replace,
    registration_file::{read_registration_entries, read_registration_file},
};
use anyhow::{Context, Result, anyhow, ensure};
use bridge_domain::WslProvider;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

const FORMAT_VERSION: u16 = 1;
const MAX_TARGETS: usize = 32;
pub(super) const MAX_FILE_LENGTH: u64 = 256 * 1024;
const MAX_DISTRIBUTION_LENGTH: usize = 256;
const MAX_USER_LENGTH: usize = 256;
const MAX_HOME_LENGTH: usize = 4096;
const MAX_LABEL_LENGTH: usize = 80;
const MAX_LEGACY_ENTRIES: usize = 32;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WslTarget {
    pub id: String,
    pub distribution: String,
    pub user: String,
    pub codex_home: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WslTargetFile {
    format_version: u16,
    targets: Vec<WslTarget>,
}

#[derive(Clone)]
pub struct WslTargetRegistry {
    path: PathBuf,
    targets: Arc<RwLock<Vec<WslTarget>>>,
}

impl WslTargetRegistry {
    pub fn open(directory: &Directory) -> Result<Self> {
        let path = directory.root().join("wsl-targets.json");
        let targets = read_targets(&path)?;
        Ok(Self {
            path,
            targets: Arc::new(RwLock::new(targets)),
        })
    }

    pub fn list(&self) -> Result<Vec<WslTarget>> {
        let mut targets = self
            .targets
            .read()
            .map_err(|_| anyhow!("WSL 目标登记锁已损坏"))?
            .clone();
        targets.sort_by(|first, second| {
            first
                .label
                .to_lowercase()
                .cmp(&second.label.to_lowercase())
                .then_with(|| first.distribution.cmp(&second.distribution))
                .then_with(|| first.user.cmp(&second.user))
                .then_with(|| first.codex_home.cmp(&second.codex_home))
                .then_with(|| first.id.cmp(&second.id))
        });
        Ok(targets)
    }

    pub fn get(&self, id: &str) -> Result<Option<WslTarget>> {
        validate_id(id)?;
        Ok(self
            .targets
            .read()
            .map_err(|_| anyhow!("WSL 目标登记锁已损坏"))?
            .iter()
            .find(|target| target.id == id && target.enabled)
            .cloned())
    }

    pub fn register(
        &self,
        distribution: &str,
        user: &str,
        codex_home: &str,
        label: &str,
    ) -> Result<WslTarget> {
        let candidate = new_target(distribution, user, codex_home, label)?;
        let mut targets = self
            .targets
            .write()
            .map_err(|_| anyhow!("WSL 目标登记锁已损坏"))?;
        if let Some(index) = targets.iter().position(|target| target.id == candidate.id) {
            ensure!(
                same_identity(&targets[index], &candidate),
                "WSL 目标标识发生冲突"
            );
            if targets[index] == candidate {
                return Ok(candidate);
            }
            let previous = targets[index].clone();
            targets[index] = candidate.clone();
            if let Err(error) = write_targets(&self.path, &targets) {
                targets[index] = previous;
                return Err(error);
            }
            return Ok(candidate);
        }
        ensure!(targets.len() < MAX_TARGETS, "WSL 目标数量超过上限");
        targets.push(candidate.clone());
        if let Err(error) = write_targets(&self.path, &targets) {
            targets.pop();
            return Err(error);
        }
        Ok(candidate)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<WslTarget> {
        validate_id(id)?;
        let mut targets = self
            .targets
            .write()
            .map_err(|_| anyhow!("WSL 目标登记锁已损坏"))?;
        let index = targets
            .iter()
            .position(|target| target.id == id)
            .context("WSL 目标未登记")?;
        if targets[index].enabled == enabled {
            return Ok(targets[index].clone());
        }
        let previous = targets[index].enabled;
        targets[index].enabled = enabled;
        if let Err(error) = write_targets(&self.path, &targets) {
            targets[index].enabled = previous;
            return Err(error);
        }
        Ok(targets[index].clone())
    }

    pub fn import_legacy_targets(&self, imported: &[WslTarget]) -> Result<usize> {
        ensure!(
            imported.len() <= MAX_LEGACY_ENTRIES,
            "旧 WSL 目标数量超过安全上限"
        );
        let mut imported_ids = HashSet::with_capacity(imported.len());
        for target in imported {
            validate_target(target)?;
            ensure!(
                imported_ids.insert(target.id.as_str()),
                "旧 WSL 目标登记包含重复标识"
            );
        }
        let mut targets = self
            .targets
            .write()
            .map_err(|_| anyhow!("WSL 目标登记锁已损坏"))?;
        let mut next = targets.clone();
        let mut added = 0;
        for candidate in imported {
            if let Some(existing) = next.iter().find(|target| target.id == candidate.id) {
                ensure!(
                    same_identity(existing, candidate),
                    "WSL 目标标识与现有登记身份冲突"
                );
                continue;
            }
            ensure!(next.len() < MAX_TARGETS, "WSL 目标数量超过上限");
            next.push(candidate.clone());
            added += 1;
        }
        if added == 0 {
            return Ok(0);
        }
        write_targets(&self.path, &next)?;
        *targets = next;
        Ok(added)
    }
}

pub fn read_legacy_wsl_targets(entries_directory: &Path) -> Result<Vec<WslTarget>> {
    let entries: Vec<serde_json::Value> =
        read_registration_entries(entries_directory, MAX_FILE_LENGTH)?;
    ensure!(
        entries.len() <= MAX_LEGACY_ENTRIES,
        "旧 Codex 入口数量超过安全上限"
    );
    let mut targets = Vec::new();
    let mut ids = HashSet::with_capacity(entries.len());
    for entry in &entries {
        let object = entry.as_object().context("旧 Codex 入口格式无效")?;
        if object.get("kind").and_then(serde_json::Value::as_str) == Some("codex-local") {
            continue;
        }
        let id = legacy_text(object.get("id"), 36, "旧 WSL 入口标识")?;
        let kind = object
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("wsl-cli");
        ensure!(
            kind == "wsl-cli" && id.starts_with("wsl:"),
            "旧 Codex 入口类型无效"
        );
        ensure!(
            object.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "id" | "kind"
                        | "distribution"
                        | "user"
                        | "home"
                        | "label"
                        | "enabled"
                        | "windowsHome"
                )
            }),
            "旧 WSL 入口包含不支持的字段"
        );
        let distribution = legacy_text(
            object.get("distribution"),
            MAX_DISTRIBUTION_LENGTH,
            "旧 WSL 发行版",
        )?;
        let user = legacy_text(object.get("user"), MAX_USER_LENGTH, "旧 WSL 用户")?;
        let codex_home = legacy_text(object.get("home"), MAX_HOME_LENGTH, "旧 WSL Codex 目录")?;
        let label = legacy_text(object.get("label"), MAX_LABEL_LENGTH, "旧 WSL 显示名称")?;
        let enabled = object.get("enabled").map_or(Ok(true), |value| {
            value.as_bool().context("旧 WSL 启用状态无效")
        })?;
        let target = WslTarget {
            id,
            distribution,
            user,
            codex_home,
            label,
            enabled,
        };
        validate_target(&target)?;
        ensure!(ids.insert(target.id.clone()), "旧 WSL 入口包含重复标识");
        targets.push(target);
    }
    targets.sort_by(|first, second| first.id.cmp(&second.id));
    Ok(targets)
}

fn legacy_text(value: Option<&serde_json::Value>, max: usize, label: &str) -> Result<String> {
    let value = value
        .and_then(serde_json::Value::as_str)
        .with_context(|| format!("{label}无效"))?;
    ensure!(
        !value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control),
        "{label}无效"
    );
    Ok(value.to_owned())
}

pub fn wsl_target_id(distribution: &str, user: &str, codex_home: &str) -> Result<String> {
    profile_id(WslProvider::Codex, distribution, user, codex_home)
}

pub(super) fn profile_id(
    provider: WslProvider,
    distribution: &str,
    user: &str,
    codex_home: &str,
) -> Result<String> {
    validate_distribution(distribution)?;
    validate_user(user)?;
    validate_codex_home(codex_home)?;

    let distribution = serde_json::to_string(distribution)?;
    let user = serde_json::to_string(user)?;
    let codex_home = serde_json::to_string(codex_home)?;
    let python_compatible = format!("[{distribution}, {user}, {codex_home}]");
    let digest = hex::encode(Sha256::digest(python_compatible.as_bytes()));
    let prefix = match provider {
        WslProvider::Codex => "wsl",
        WslProvider::Claude => "wsl-claude",
    };
    Ok(format!("{prefix}:{}", &digest[..32]))
}

fn new_target(distribution: &str, user: &str, codex_home: &str, label: &str) -> Result<WslTarget> {
    let target = WslTarget {
        id: wsl_target_id(distribution, user, codex_home)?,
        distribution: distribution.to_owned(),
        user: user.to_owned(),
        codex_home: codex_home.to_owned(),
        label: label.to_owned(),
        enabled: true,
    };
    validate_target(&target)?;
    Ok(target)
}

fn read_targets(path: &Path) -> Result<Vec<WslTarget>> {
    let Some(bytes) = read_registration_file(path, MAX_FILE_LENGTH)? else {
        return Ok(Vec::new());
    };
    let registry: WslTargetFile =
        serde_json::from_slice(&bytes).context("WSL 目标登记文件格式无效")?;
    ensure!(
        registry.format_version == FORMAT_VERSION,
        "不支持的 WSL 目标登记版本"
    );
    ensure!(
        registry.targets.len() <= MAX_TARGETS,
        "WSL 目标数量超过安全上限"
    );
    let mut ids = HashSet::with_capacity(registry.targets.len());
    for target in &registry.targets {
        validate_target(target)?;
        ensure!(ids.insert(&target.id), "WSL 目标登记包含重复标识");
    }
    Ok(registry.targets)
}

fn write_targets(path: &Path, targets: &[WslTarget]) -> Result<()> {
    ensure!(targets.len() <= MAX_TARGETS, "WSL 目标数量超过安全上限");
    let mut ids = HashSet::with_capacity(targets.len());
    for target in targets {
        validate_target(target)?;
        ensure!(ids.insert(&target.id), "WSL 目标登记包含重复标识");
    }
    let bytes = serde_json::to_vec_pretty(&WslTargetFile {
        format_version: FORMAT_VERSION,
        targets: targets.to_vec(),
    })?;
    persist_registry(path, &bytes)
}

pub(super) fn persist_registry(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 <= MAX_FILE_LENGTH,
        "WSL 目标登记文件超过安全上限"
    );
    if let Err(error) = replace(path, bytes)
        && read_registration_file(path, MAX_FILE_LENGTH)?.as_deref() != Some(bytes)
    {
        return Err(error).context("无法原子保存 WSL 目标登记");
    }
    Ok(())
}

fn validate_target(target: &WslTarget) -> Result<()> {
    ensure!(
        target.id == wsl_target_id(&target.distribution, &target.user, &target.codex_home)?,
        "WSL 目标标识与运行身份不匹配"
    );
    validate_label(&target.label)
}

pub(super) fn validate_label(label: &str) -> Result<()> {
    ensure!(
        !label.trim().is_empty()
            && label.trim() == label
            && label.chars().count() <= MAX_LABEL_LENGTH
            && !label.chars().any(char::is_control),
        "WSL 接入名称无效"
    );
    Ok(())
}

fn validate_distribution(distribution: &str) -> Result<()> {
    ensure!(
        !distribution.is_empty()
            && distribution.trim() == distribution
            && distribution.chars().count() <= MAX_DISTRIBUTION_LENGTH
            && !distribution.starts_with('-')
            && !distribution.chars().any(char::is_control),
        "WSL 发行版名称无效"
    );
    Ok(())
}

fn validate_user(user: &str) -> Result<()> {
    ensure!(
        !user.is_empty()
            && user.trim() == user
            && user.chars().count() <= MAX_USER_LENGTH
            && !user.starts_with('-')
            && !user.chars().any(char::is_control),
        "WSL Linux 用户名无效"
    );
    Ok(())
}

fn validate_codex_home(home: &str) -> Result<()> {
    ensure!(
        home.starts_with('/')
            && !home.starts_with("//")
            && home.len() > 1
            && home.len() <= MAX_HOME_LENGTH
            && !home.contains('\\')
            && !home.chars().any(char::is_control)
            && home
                .split('/')
                .skip(1)
                .all(|component| !component.is_empty() && component != "." && component != ".."),
        "WSL Codex 配置目录必须是规范的 Linux 绝对路径"
    );
    Ok(())
}

fn validate_id(id: &str) -> Result<()> {
    ensure!(
        id.len() == 36
            && id.starts_with("wsl:")
            && id[4..]
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
        "WSL 目标标识无效"
    );
    Ok(())
}

fn same_identity(first: &WslTarget, second: &WslTarget) -> bool {
    first.distribution == second.distribution
        && first.user == second.user
        && first.codex_home == second.codex_home
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn host_id_matches_python_json_spacing_and_unicode_contract() -> Result<()> {
        assert_eq!(
            wsl_target_id("Ubuntu", "alice", "/home/alice/.codex")?,
            "wsl:bed1ade859057986b45dd7538d9239cc"
        );
        assert_eq!(
            wsl_target_id("Ubuntu 龍", "álïce", "/home/álïce/.codex")?,
            "wsl:c0c0fb09895bc81104acf9640f5a2c28"
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_target_identity_and_option_shaped_values() {
        for (distribution, user, home) in [
            ("", "alice", "/home/alice/.codex"),
            ("-d", "alice", "/home/alice/.codex"),
            ("Ubuntu", "-u", "/home/alice/.codex"),
            ("Ubuntu", "alice", "relative/.codex"),
            ("Ubuntu", "alice", "/home/../alice/.codex"),
            (
                "Ubuntu",
                "alice",
                r"\wsl.localhost\Ubuntu\home\alice\.codex",
            ),
        ] {
            assert!(wsl_target_id(distribution, user, home).is_err());
        }
    }

    #[test]
    fn persists_targets_with_identity_validation_and_explicit_enablement() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("gateway"))?;
        let registry = WslTargetRegistry::open(&directory)?;
        let target = registry.register("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu dev")?;
        assert_eq!(registry.get(&target.id)?, Some(target.clone()));
        assert_eq!(registry.list()?, vec![target.clone()]);

        let disabled = registry.set_enabled(&target.id, false)?;
        assert!(!disabled.enabled);
        assert_eq!(registry.get(&target.id)?, None);
        assert_eq!(WslTargetRegistry::open(&directory)?.list()?, vec![disabled]);
        Ok(())
    }

    #[test]
    fn imports_legacy_wsl_rows_without_local_entries_or_windows_paths() -> Result<()> {
        let root = tempfile::tempdir()?;
        let old = root.path().join("legacy/codex-entries");
        fs::create_dir_all(&old)?;
        let id = wsl_target_id("Ubuntu", "alice", "/home/alice/.codex")?;
        let source = serde_json::to_vec(&serde_json::json!({
            "version":1,
            "entries":[
                {"id":"codex:local","kind":"codex-local","home":"C:\\codex","label":"Local",
                    "directoryIdentity":[1,2],"enabled":true},
                {"id":id,"distribution":"Ubuntu","user":"alice","home":"/home/alice/.codex",
                    "windowsHome":"\\\\wsl.localhost\\Ubuntu\\home\\alice\\.codex",
                    "label":"Ubuntu dev","enabled":false}
            ]
        }))?;
        fs::write(old.join("entries.json"), &source)?;

        let imported = read_legacy_wsl_targets(&old)?;
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].id, id);
        assert_eq!(imported[0].codex_home, "/home/alice/.codex");
        assert!(!imported[0].enabled);
        assert!(!serde_json::to_string(&imported)?.contains("windowsHome"));

        let directory = Directory::open(root.path().join("rust"))?;
        let registry = WslTargetRegistry::open(&directory)?;
        assert_eq!(registry.import_legacy_targets(&imported)?, 1);
        assert_eq!(registry.import_legacy_targets(&imported)?, 0);
        assert_eq!(registry.list()?, imported);
        assert_eq!(fs::read(old.join("entries.json"))?, source);
        Ok(())
    }

    #[test]
    fn legacy_wsl_import_rejects_forged_ids_unknown_fields_and_invalid_versions() -> Result<()> {
        let root = tempfile::tempdir()?;
        let old = root.path().join("legacy");
        fs::create_dir_all(&old)?;
        let valid = serde_json::json!({"id":"wsl:00000000000000000000000000000000",
            "distribution":"Ubuntu","user":"alice","home":"/home/alice/.codex","label":"Ubuntu"});
        let mut unknown_field = valid.clone();
        unknown_field
            .as_object_mut()
            .context("fixture must be an object")?
            .insert("extra".into(), serde_json::json!("x"));
        for value in [
            serde_json::json!({"version":2,"entries":[valid.clone()]}),
            serde_json::json!({"version":1,"entries":[unknown_field]}),
            serde_json::json!({"version":1,"entries":[valid.clone()]}),
        ] {
            fs::write(old.join("entries.json"), serde_json::to_vec(&value)?)?;
            assert!(read_legacy_wsl_targets(&old).is_err());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn legacy_wsl_import_rejects_linked_index_file() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let old = root.path().join("legacy");
        fs::create_dir_all(&old)?;
        let outside = root.path().join("outside.json");
        fs::write(&outside, br#"{"version":1,"entries":[]}"#)?;
        symlink(outside, old.join("entries.json"))?;
        assert!(read_legacy_wsl_targets(&old).is_err());
        Ok(())
    }

    #[test]
    fn legacy_import_identity_conflict_does_not_overwrite_existing_target() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("rust"))?;
        let registry = WslTargetRegistry::open(&directory)?;
        let current = registry.register("Ubuntu", "alice", "/home/alice/.codex", "Current")?;
        let conflicting = WslTarget {
            id: current.id.clone(),
            distribution: "Ubuntu".into(),
            user: "bob".into(),
            codex_home: "/home/bob/.codex".into(),
            label: "Conflict".into(),
            enabled: true,
        };
        assert!(registry.import_legacy_targets(&[conflicting]).is_err());
        assert_eq!(registry.list()?, vec![current]);
        Ok(())
    }

    #[test]
    fn corrupt_identity_and_duplicate_file_rows_fail_closed() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("gateway"))?;
        let path = directory.root().join("wsl-targets.json");
        let valid = new_target("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu")?;
        let mut forged = valid.clone();
        forged.user = "bob".into();
        std::fs::write(
            &path,
            serde_json::to_vec(&WslTargetFile {
                format_version: FORMAT_VERSION,
                targets: vec![forged],
            })?,
        )?;
        assert!(WslTargetRegistry::open(&directory).is_err());

        std::fs::write(
            &path,
            serde_json::to_vec(&WslTargetFile {
                format_version: FORMAT_VERSION,
                targets: vec![valid.clone(), valid],
            })?,
        )?;
        assert!(WslTargetRegistry::open(&directory).is_err());
        Ok(())
    }
}
