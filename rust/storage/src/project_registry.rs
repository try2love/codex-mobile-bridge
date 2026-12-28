use crate::{Directory, profile::replace};
use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
};

const FORMAT_VERSION: u16 = 1;
const MAX_PROJECTS: usize = 200;
const MAX_CWD_LENGTH: usize = 4096;
const MAX_OBJECT_ID_LENGTH: usize = 512;
const MAX_NAME_LENGTH: usize = 200;
const MAX_KEY_LENGTH: usize = 128;
const MAX_FILE_LENGTH: u64 = 256 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectEntry {
    pub key: String,
    pub cwd: String,
    pub object_id: String,
    pub name: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistryFile {
    format_version: u16,
    projects: Vec<ProjectEntry>,
}

#[derive(Clone)]
pub struct ProjectRegistry {
    path: PathBuf,
    projects: Arc<RwLock<Vec<ProjectEntry>>>,
}

impl ProjectRegistry {
    pub fn open(directory: &Directory) -> Result<Self> {
        Self::open_file(directory.root().join("projects.json"))
    }

    pub fn open_cli(directory: &Directory) -> Result<Self> {
        Self::open_file(directory.root().join("cli-projects.json"))
    }

    fn open_file(path: PathBuf) -> Result<Self> {
        let projects = read_projects(&path)?;
        Ok(Self {
            path,
            projects: Arc::new(RwLock::new(projects)),
        })
    }

    pub fn list(&self) -> Result<Vec<ProjectEntry>> {
        let mut projects = self
            .projects
            .read()
            .map_err(|_| anyhow!("项目登记锁已损坏"))?
            .clone();
        projects.sort_by(|first, second| {
            first
                .name
                .to_lowercase()
                .cmp(&second.name.to_lowercase())
                .then_with(|| first.cwd.cmp(&second.cwd))
                .then_with(|| first.key.cmp(&second.key))
        });
        Ok(projects)
    }

    pub fn get(&self, key: &str) -> Result<Option<ProjectEntry>> {
        ensure!(
            !key.is_empty() && key.len() <= MAX_KEY_LENGTH && !key.chars().any(char::is_control),
            "项目标识无效"
        );
        Ok(self
            .projects
            .read()
            .map_err(|_| anyhow!("项目登记锁已损坏"))?
            .iter()
            .find(|project| project.key == key)
            .cloned())
    }

    pub fn candidate(cwd: &str, object_id: &str) -> Result<ProjectEntry> {
        new_entry(cwd, object_id)
    }

    pub fn save(&self, cwd: &str, object_id: &str) -> Result<ProjectEntry> {
        let entry = new_entry(cwd, object_id)?;
        let mut projects = self
            .projects
            .write()
            .map_err(|_| anyhow!("项目登记锁已损坏"))?;

        if let Some(existing) = projects.iter().find(|project| project.key == entry.key) {
            ensure!(
                existing.cwd == entry.cwd
                    && existing.object_id == entry.object_id
                    && existing.name == entry.name,
                "项目登记摘要冲突"
            );
            return Ok(existing.clone());
        }

        let previous = projects.clone();
        projects.retain(|project| project.cwd != entry.cwd);
        projects.push(entry.clone());
        if let Err(error) = write_projects(&self.path, &projects) {
            *projects = previous;
            return Err(error);
        }
        Ok(entry)
    }
}

fn read_projects(path: &Path) -> Result<Vec<ProjectEntry>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("无法读取项目登记文件元数据"),
    };
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "项目登记路径不是普通文件"
    );
    ensure!(
        metadata.len() <= MAX_FILE_LENGTH,
        "项目登记文件超过安全上限"
    );
    let bytes = fs::read(path).context("无法读取项目登记文件")?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE_LENGTH,
        "项目登记文件超过安全上限"
    );
    let registry: RegistryFile = serde_json::from_slice(&bytes).context("项目登记文件格式无效")?;
    ensure!(
        registry.format_version == FORMAT_VERSION,
        "不支持的项目登记文件版本"
    );
    ensure!(
        registry.projects.len() <= MAX_PROJECTS,
        "项目登记数量超过安全上限"
    );

    let mut keys = HashSet::with_capacity(registry.projects.len());
    let mut paths = HashSet::with_capacity(registry.projects.len());
    for project in &registry.projects {
        validate_entry(project)?;
        ensure!(keys.insert(&project.key), "项目登记包含重复标识");
        ensure!(paths.insert(&project.cwd), "项目登记包含重复路径");
    }
    Ok(registry.projects)
}

fn write_projects(path: &Path, projects: &[ProjectEntry]) -> Result<()> {
    ensure!(projects.len() <= MAX_PROJECTS, "项目登记数量超过安全上限");
    for project in projects {
        validate_entry(project)?;
    }
    let bytes = serde_json::to_vec_pretty(&RegistryFile {
        format_version: FORMAT_VERSION,
        projects: projects.to_vec(),
    })?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE_LENGTH,
        "项目登记文件超过安全上限"
    );
    replace(path, &bytes).context("无法原子保存项目登记")
}

fn new_entry(cwd: &str, object_id: &str) -> Result<ProjectEntry> {
    validate_cwd(cwd)?;
    validate_object_id(object_id)?;
    let name = project_name(cwd)?;
    let key = project_key(cwd, object_id);
    let entry = ProjectEntry {
        key,
        cwd: cwd.to_owned(),
        object_id: object_id.to_owned(),
        name,
    };
    validate_entry(&entry)?;
    Ok(entry)
}

fn validate_entry(project: &ProjectEntry) -> Result<()> {
    validate_cwd(&project.cwd)?;
    validate_object_id(&project.object_id)?;
    ensure!(
        project.name == project_name(&project.cwd)?,
        "项目登记名称与路径不匹配"
    );
    ensure!(
        project.key == project_key(&project.cwd, &project.object_id),
        "项目登记标识与目录身份不匹配"
    );
    ensure!(
        project.key.len() <= MAX_KEY_LENGTH && !project.key.chars().any(char::is_control),
        "项目登记标识无效"
    );
    Ok(())
}

fn validate_cwd(cwd: &str) -> Result<()> {
    ensure!(
        !cwd.is_empty()
            && cwd.chars().count() <= MAX_CWD_LENGTH
            && !cwd.chars().any(char::is_control),
        "项目路径无效"
    );
    let path = Path::new(cwd);
    ensure!(path.is_absolute(), "项目路径必须是绝对路径");
    ensure!(
        !path
            .components()
            .any(|component| component == Component::ParentDir),
        "项目路径不得包含父目录组件"
    );
    Ok(())
}

fn validate_object_id(object_id: &str) -> Result<()> {
    ensure!(
        !object_id.is_empty()
            && object_id.len() <= MAX_OBJECT_ID_LENGTH
            && !object_id.chars().any(char::is_control),
        "项目目录身份无效"
    );
    Ok(())
}

fn project_name(cwd: &str) -> Result<String> {
    let path = Path::new(cwd);
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            path.components()
                .next_back()
                .map(|value| value.as_os_str().to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| cwd.to_owned());
    ensure!(
        !name.is_empty()
            && name.chars().count() <= MAX_NAME_LENGTH
            && !name.chars().any(char::is_control),
        "项目名称无效"
    );
    Ok(name)
}

fn project_key(cwd: &str, object_id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cmb-local-project-v1\0");
    digest.update(cwd.as_bytes());
    digest.update([0]);
    digest.update(object_id.as_bytes());
    format!("local|directory:{}", hex::encode(digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Directory;
    use std::thread;

    fn registry() -> Result<(tempfile::TempDir, Directory, ProjectRegistry)> {
        let temp = tempfile::tempdir()?;
        let directory = Directory::open(temp.path().join("profile"))?;
        let registry = ProjectRegistry::open(&directory)?;
        Ok((temp, directory, registry))
    }

    #[test]
    fn saves_and_reopens_project_entries_with_a_stable_key() -> Result<()> {
        let (_temp, directory, registry) = registry()?;
        let cwd = std::env::current_dir()?.to_string_lossy().into_owned();
        let first = registry.save(&cwd, "volume:directory:123")?;
        assert!(first.key.starts_with("local|directory:"));
        assert_eq!(
            first.name,
            Path::new(&cwd).file_name().unwrap().to_string_lossy()
        );

        drop(registry);
        let reopened = ProjectRegistry::open(&directory)?;
        assert_eq!(reopened.get(&first.key)?, Some(first.clone()));
        assert_eq!(reopened.list()?, vec![first]);
        Ok(())
    }

    #[test]
    fn repeated_save_is_idempotent_and_identity_change_replaces_stale_path() -> Result<()> {
        let (_temp, _directory, registry) = registry()?;
        let cwd = std::env::current_dir()?.to_string_lossy().into_owned();
        let first = registry.save(&cwd, "volume:directory:123")?;
        let path = registry.path.clone();
        let bytes = fs::read(&path)?;

        assert_eq!(registry.save(&cwd, "volume:directory:123")?, first);
        assert_eq!(fs::read(path)?, bytes);

        let replacement = registry.save(&cwd, "volume:directory:456")?;
        assert_ne!(replacement.key, first.key);
        assert_eq!(registry.list()?, vec![replacement]);
        assert!(registry.get(&first.key)?.is_none());
        Ok(())
    }

    #[test]
    fn rejects_malformed_fields_and_corrupt_registry_records() -> Result<()> {
        let (_temp, directory, registry) = registry()?;
        let cwd = std::env::current_dir()?.to_string_lossy().into_owned();
        let entry = registry.save(&cwd, "volume:directory:123")?;
        let path = registry.path.clone();

        let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        value["projects"][0]["key"] = serde_json::json!("local|directory:forged");
        fs::write(&path, serde_json::to_vec(&value)?)?;
        assert!(ProjectRegistry::open(&directory).is_err());

        fs::write(
            &path,
            serde_json::json!({"formatVersion":99,"projects":[entry]}).to_string(),
        )?;
        assert!(ProjectRegistry::open(&directory).is_err());
        assert!(registry.save("relative/path", "valid").is_err());
        assert!(
            registry
                .save(&cwd, &"x".repeat(MAX_OBJECT_ID_LENGTH + 1))
                .is_err()
        );
        assert!(registry.save(&cwd, "bad\nidentity").is_err());
        Ok(())
    }

    #[test]
    fn concurrent_saves_are_serialized_and_persisted() -> Result<()> {
        let (_temp, directory, registry) = registry()?;
        let root = std::env::current_dir()?;
        let handles = (0..8)
            .map(|index| {
                let registry = registry.clone();
                let path = root.join(format!("project-{index}"));
                thread::spawn(move || {
                    registry.save(&path.to_string_lossy(), &format!("identity-{index}"))
                })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            handle.join().unwrap()?;
        }
        assert_eq!(registry.list()?.len(), 8);
        assert_eq!(ProjectRegistry::open(&directory)?.list()?.len(), 8);
        Ok(())
    }
}
