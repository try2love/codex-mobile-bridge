use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

use crate::{Directory, replace};

const CONFIG_FILE: &str = "harness.json";
const IMPORT_FILE: &str = "harness-import.json";
const MAX_IMPORT_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HarnessConfig {
    pub executable: String,
    pub workspace: String,
    pub home: String,
}

impl HarnessConfig {
    pub fn defaults_for(directory: &Path) -> Self {
        Self {
            executable: String::new(),
            workspace: String::new(),
            home: display_path(&directory.join("harness-home")),
        }
    }

    fn read(bytes: &[u8], directory: &Path) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes).context("Harness 配置 JSON 无效")?;
        let object = value.as_object().context("Harness 配置必须是 JSON 对象")?;
        let default = Self::defaults_for(directory);
        Ok(Self {
            executable: read_field(object, "executable", default.executable)?,
            workspace: read_field(object, "workspace", default.workspace)?,
            home: read_field(object, "home", default.home)?,
        })
    }

    fn validate_and_normalize(self) -> Result<Self> {
        let executable = normalize_path(&self.executable, "Harness 程序")?;
        let workspace = normalize_path(&self.workspace, "工作目录")?;
        let home = normalize_path(&self.home, "Harness 数据目录")?;
        let extension = executable.extension().and_then(|value| value.to_str());
        ensure!(
            !extension.is_some_and(|value| {
                value.eq_ignore_ascii_case("cmd") || value.eq_ignore_ascii_case("bat")
            }),
            "请选择 Harness 可执行程序或 npm 包中的 JavaScript 入口，不支持批处理启动器"
        );
        ensure!(executable.is_file(), "Harness 程序或工作目录不存在");
        ensure!(workspace.is_dir(), "Harness 程序或工作目录不存在");
        ensure!(
            !home.exists() || home.is_dir(),
            "Harness 数据目录必须是文件夹"
        );
        Ok(Self {
            executable: path_string(&executable)?,
            workspace: path_string(&workspace)?,
            home: path_string(&home)?,
        })
    }
}

pub struct HarnessConfigStore {
    directory: PathBuf,
}

impl HarnessConfigStore {
    pub fn new(directory: &Directory) -> Self {
        Self {
            directory: directory.root().to_path_buf(),
        }
    }

    pub fn load(&self) -> Result<HarnessConfig> {
        let path = self.config_path();
        let bytes = match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                ensure!(
                    metadata.is_file() && !metadata.file_type().is_symlink(),
                    "拒绝链接 Harness 配置文件"
                );
                fs::read(path)?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(HarnessConfig::defaults_for(&self.directory));
            }
            Err(error) => return Err(error.into()),
        };
        HarnessConfig::read(&bytes, &self.directory)
    }

    pub fn save(&self, config: HarnessConfig) -> Result<HarnessConfig> {
        self.save_checked(config, |_| Ok(()))
    }

    pub fn save_checked(
        &self,
        config: HarnessConfig,
        check: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<HarnessConfig> {
        let config = config.validate_and_normalize()?;
        check(Path::new(&config.home))?;
        let path = self.config_path();
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "拒绝链接 Harness 配置文件"
            );
        }
        let bytes = serde_json::to_vec_pretty(&config)?;
        replace(&path, &bytes)?;
        Ok(config)
    }

    pub fn import_legacy_once(&self, legacy_data_dir: &Path) -> Result<bool> {
        let marker = self.directory.join(IMPORT_FILE);
        if marker_exists(&marker)? {
            return Ok(false);
        }
        if self.config_path().try_exists()? {
            write_import_marker(
                &marker,
                json!({"formatVersion":1,"status":"skipped-existing"}),
            )?;
            return Ok(false);
        }

        ensure!(
            legacy_data_dir.is_absolute(),
            "旧 Harness 资料目录必须使用绝对路径"
        );
        let metadata = fs::symlink_metadata(legacy_data_dir).with_context(|| {
            format!("无法读取旧 Harness 资料目录：{}", legacy_data_dir.display())
        })?;
        ensure!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "拒绝链接旧 Harness 资料目录"
        );
        let legacy_directory = legacy_data_dir.canonicalize()?;
        ensure!(
            legacy_directory != self.directory,
            "旧 Harness 资料目录与新资料目录相同"
        );
        let source = legacy_directory.join(CONFIG_FILE);
        let metadata = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "拒绝链接旧 Harness 配置文件"
        );
        ensure!(
            metadata.len() <= MAX_IMPORT_BYTES,
            "旧 Harness 配置文件过大"
        );
        let bytes = fs::read(&source)?;
        let config = HarnessConfig::read(&bytes, &self.directory)?.validate_and_normalize()?;
        ensure!(
            fs::read(&source)? == bytes,
            "旧 Harness 配置在迁移期间发生变化，请关闭旧版 Bridge 后重试"
        );
        let output = serde_json::to_vec_pretty(&config)?;
        if !write_new(&self.config_path(), &output)? {
            write_import_marker(
                &marker,
                json!({"formatVersion":1,"status":"skipped-existing"}),
            )?;
            return Ok(false);
        }
        let migration = json!({
            "formatVersion": 1,
            "status": "imported",
            "source": legacy_directory,
            "sha256": hex::encode(Sha256::digest(&bytes)),
            "scope": ["executable", "workspace", "home"]
        });
        write_import_marker(&marker, migration)?;
        Ok(true)
    }

    fn config_path(&self) -> PathBuf {
        self.directory.join(CONFIG_FILE)
    }
}

fn read_field(
    object: &serde_json::Map<String, Value>,
    key: &str,
    default: String,
) -> Result<String> {
    match object.get(key) {
        None => Ok(default),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(_) => anyhow::bail!("Harness 配置字段 {key} 必须是字符串"),
    }
}

fn normalize_path(value: &str, name: &str) -> Result<PathBuf> {
    ensure!(
        !value.trim().is_empty() && !value.chars().any(char::is_control),
        "请填写 Harness 程序、工作目录和数据目录"
    );
    let expanded = expand_home(value)?;
    let path = PathBuf::from(expanded);
    let absolute = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => {
                normalized.push(part);
                match fs::symlink_metadata(&normalized) {
                    Ok(_) => normalized = normalized.canonicalize()?,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(error).with_context(|| format!("无法解析{name}路径"));
                    }
                }
            }
        }
    }
    Ok(normalized)
}

fn expand_home(value: &str) -> Result<String> {
    let separator = std::path::MAIN_SEPARATOR;
    if value == "~" {
        return home_directory()
            .map(|home| home.to_string_lossy().into_owned())
            .context("无法展开用户主目录");
    }
    let rest = value.strip_prefix(&format!("~{separator}")).or({
        #[cfg(windows)]
        {
            value.strip_prefix("~/").or(value.strip_prefix("~\\"))
        }
        #[cfg(not(windows))]
        {
            None
        }
    });
    let Some(rest) = rest else {
        return Ok(value.to_owned());
    };
    Ok(home_directory()
        .context("无法展开用户主目录")?
        .join(rest)
        .to_string_lossy()
        .into_owned())
}

fn home_directory() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn path_string(path: &Path) -> Result<String> {
    path.to_str().context("Harness 路径必须是有效 UTF-8")?;
    Ok(display_path(path))
}

fn display_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{unc}");
        }
        if let Some(local) = value.strip_prefix(r"\\?\") {
            return local.to_owned();
        }
    }
    value.into_owned()
}

fn marker_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "拒绝链接 Harness 迁移记录"
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<bool> {
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("Harness 资料目录不可用")?)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn write_import_marker(path: &Path, value: Value) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&value)?;
    let _ = write_new(path, &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn directory(root: &TempDir) -> Directory {
        Directory::open(root.path().join("new-data")).unwrap()
    }

    fn valid_config(root: &Path) -> HarnessConfig {
        let executable = root.join("harness-bin");
        let workspace = root.join("workspace");
        fs::write(&executable, "fixture").unwrap();
        fs::create_dir_all(&workspace).unwrap();
        HarnessConfig {
            executable: executable.to_string_lossy().into_owned(),
            workspace: workspace.to_string_lossy().into_owned(),
            home: root.join("harness-home").to_string_lossy().into_owned(),
        }
    }

    #[test]
    fn missing_and_partial_configuration_use_directory_defaults() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        let defaults = store.load().unwrap();
        assert_eq!(defaults, HarnessConfig::defaults_for(directory.root()));

        fs::write(
            directory.root().join(CONFIG_FILE),
            br#"{"workspace":"fixture-workspace","obsolete":true}"#,
        )
        .unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.executable, "");
        assert_eq!(loaded.workspace, "fixture-workspace");
        assert_eq!(
            loaded.home,
            HarnessConfig::defaults_for(directory.root()).home
        );
    }

    #[test]
    fn malformed_json_and_wrong_field_types_are_rejected() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        fs::write(directory.root().join(CONFIG_FILE), b"{").unwrap();
        assert!(store.load().is_err());
        fs::write(
            directory.root().join(CONFIG_FILE),
            br#"{"executable":null}"#,
        )
        .unwrap();
        assert!(store.load().is_err());
    }

    #[test]
    fn save_normalizes_paths_and_persists_only_known_fields() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        let config = valid_config(root.path());
        let saved = store.save(config).unwrap();
        assert!(Path::new(&saved.executable).is_absolute());
        assert!(Path::new(&saved.workspace).is_absolute());
        assert_eq!(store.load().unwrap(), saved);
        let value: Value =
            serde_json::from_slice(&fs::read(directory.root().join(CONFIG_FILE)).unwrap()).unwrap();
        assert_eq!(
            value.as_object().unwrap().keys().collect::<Vec<_>>(),
            vec!["executable", "home", "workspace"]
        );
    }

    #[test]
    fn save_rejects_blank_control_characters_and_invalid_paths() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        let valid = valid_config(root.path());
        let mut invalid = valid.clone();
        invalid.executable = " \n ".into();
        assert!(store.save(invalid).is_err());
        let mut invalid = valid.clone();
        invalid.workspace.push('\u{7f}');
        assert!(store.save(invalid).is_err());
        let mut invalid = valid.clone();
        invalid.executable = root.path().join("missing").to_string_lossy().into_owned();
        assert!(store.save(invalid).is_err());
        let batch_file = root.path().join("harness.cmd");
        fs::write(&batch_file, "fixture").unwrap();
        let mut invalid = valid.clone();
        invalid.executable = batch_file.to_string_lossy().into_owned();
        assert!(store.save(invalid).is_err());
        let file_home = root.path().join("not-a-directory");
        fs::write(&file_home, "fixture").unwrap();
        let mut invalid = valid;
        invalid.home = file_home.to_string_lossy().into_owned();
        assert!(store.save(invalid).is_err());
    }

    #[test]
    fn legacy_import_is_narrow_atomic_and_runs_once() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        let legacy = root.path().join("legacy-data");
        fs::create_dir_all(&legacy).unwrap();
        let config = valid_config(root.path());
        let bytes = serde_json::to_vec(&json!({
            "executable":config.executable,
            "workspace":config.workspace,
            "obsolete":"discard me"
        }))
        .unwrap();
        fs::write(legacy.join(CONFIG_FILE), &bytes).unwrap();

        assert!(store.import_legacy_once(&legacy).unwrap());
        assert!(!store.import_legacy_once(&legacy).unwrap());
        let imported = store.load().unwrap();
        assert_eq!(
            Path::new(&imported.executable).canonicalize().unwrap(),
            Path::new(&config.executable).canonicalize().unwrap()
        );
        assert_eq!(
            Path::new(&imported.workspace).canonicalize().unwrap(),
            Path::new(&config.workspace).canonicalize().unwrap()
        );
        assert_eq!(
            imported.home,
            HarnessConfig::defaults_for(directory.root()).home
        );
        let saved: Value =
            serde_json::from_slice(&fs::read(directory.root().join(CONFIG_FILE)).unwrap()).unwrap();
        assert!(saved.get("obsolete").is_none());
        assert!(directory.root().join(IMPORT_FILE).is_file());
        assert_eq!(fs::read(legacy.join(CONFIG_FILE)).unwrap(), bytes);
    }

    #[test]
    fn existing_new_configuration_is_never_overwritten_by_import() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        let saved = store.save(valid_config(root.path())).unwrap();
        let legacy = root.path().join("legacy-data");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join(CONFIG_FILE), b"not valid json").unwrap();

        assert!(!store.import_legacy_once(&legacy).unwrap());
        assert_eq!(store.load().unwrap(), saved);
        fs::remove_file(directory.root().join(CONFIG_FILE)).unwrap();
        assert!(!store.import_legacy_once(&legacy).unwrap());
        assert!(!directory.root().join(CONFIG_FILE).exists());
    }

    #[test]
    fn failed_import_does_not_create_or_replace_the_new_configuration() {
        let root = TempDir::new().unwrap();
        let directory = directory(&root);
        let store = HarnessConfigStore::new(&directory);
        let legacy = root.path().join("legacy-data");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join(CONFIG_FILE), b"not valid json").unwrap();

        assert!(store.import_legacy_once(&legacy).is_err());
        assert!(!directory.root().join(CONFIG_FILE).exists());
        assert!(!directory.root().join(IMPORT_FILE).exists());
    }
}
