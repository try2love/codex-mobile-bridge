use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Directory, LegacyProfile, Profile, replace};

const MIGRATION_FILE: &str = "legacy-migration.json";
const MAX_LEGACY_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_LEGACY_LOCATION_BYTES: u64 = 16 * 1024;

pub fn legacy_data_dir_from_config_root(config_root: &Path) -> Result<Option<PathBuf>> {
    ensure!(
        config_root.is_absolute(),
        "旧桌面配置根目录必须使用绝对路径"
    );
    let user_data_dir = config_root.join("codex-mobile-bridge-desktop");
    let directory_metadata = match fs::symlink_metadata(&user_data_dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("无法读取旧桌面用户资料目录"),
    };
    ensure!(
        directory_metadata.is_dir() && !directory_metadata.file_type().is_symlink(),
        "拒绝链接或非普通旧桌面用户资料目录"
    );
    let directory_identity = file_identity(&directory_metadata);
    let location = user_data_dir.join("bridge-location.json");
    let metadata = match fs::symlink_metadata(&location) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("无法读取旧桌面资料位置"),
    };
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "拒绝链接或非普通旧桌面位置文件"
    );
    ensure!(
        metadata.len() <= MAX_LEGACY_LOCATION_BYTES,
        "旧桌面位置文件过大"
    );
    let before = file_identity(&metadata);
    let file = File::open(&location).context("无法打开旧桌面位置文件")?;
    let opened = file.metadata().context("无法读取旧桌面位置文件元数据")?;
    ensure!(
        opened.is_file() && opened.len() <= MAX_LEGACY_LOCATION_BYTES,
        "旧桌面位置文件不是受支持的普通文件"
    );
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(MAX_LEGACY_LOCATION_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_LEGACY_LOCATION_BYTES,
        "旧桌面位置文件过大"
    );
    let after = fs::symlink_metadata(&location).context("旧桌面位置文件已消失")?;
    ensure!(
        after.is_file()
            && !after.file_type().is_symlink()
            && file_identity(&after) == before
            && file_identity(&opened) == before,
        "旧桌面位置文件在读取期间发生变化"
    );
    let directory_after =
        fs::symlink_metadata(&user_data_dir).context("旧桌面用户资料目录已消失")?;
    ensure!(
        directory_after.is_dir()
            && !directory_after.file_type().is_symlink()
            && file_identity(&directory_after) == directory_identity,
        "旧桌面用户资料目录在读取期间发生变化"
    );
    let value: Value = serde_json::from_slice(&bytes).context("旧桌面位置文件无效")?;
    let fields = value.as_object().context("旧桌面位置文件无效")?;
    ensure!(
        fields.len() == 1 && fields.contains_key("dataDir"),
        "旧桌面位置文件包含不支持的字段"
    );
    let raw = fields
        .get("dataDir")
        .and_then(Value::as_str)
        .context("旧桌面资料目录无效")?;
    ensure!(
        !raw.is_empty() && raw.len() <= 32_768 && !raw.chars().any(char::is_control),
        "旧桌面资料目录无效"
    );
    let path = PathBuf::from(raw);
    ensure!(path.is_absolute(), "旧桌面资料目录必须使用绝对路径");
    let metadata = fs::symlink_metadata(&path).context("旧桌面资料目录不存在")?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "拒绝链接或非普通旧桌面资料目录"
    );
    let target_identity = file_identity(&metadata);
    let canonical = path.canonicalize().context("旧桌面资料目录不可用")?;
    let canonical_metadata = fs::symlink_metadata(&canonical)?;
    ensure!(
        canonical_metadata.is_dir()
            && !canonical_metadata.file_type().is_symlink()
            && file_identity(&canonical_metadata) == target_identity,
        "旧桌面资料目录身份在规范化期间发生变化"
    );
    let target_after = fs::symlink_metadata(&path).context("旧桌面资料目录在核验期间消失")?;
    ensure!(
        target_after.is_dir()
            && !target_after.file_type().is_symlink()
            && file_identity(&target_after) == target_identity,
        "旧桌面资料目录在核验期间发生变化"
    );
    Ok(Some(canonical))
}

pub fn migrate_legacy_profile(directory: &Directory, legacy_data_dir: &Path) -> Result<bool> {
    if directory.configured() {
        return Ok(false);
    }
    ensure!(legacy_data_dir.is_absolute(), "旧资料目录必须使用绝对路径");
    let metadata = fs::symlink_metadata(legacy_data_dir)
        .with_context(|| format!("无法读取旧资料目录：{}", legacy_data_dir.display()))?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "拒绝链接旧资料目录"
    );
    let legacy_data_dir = legacy_data_dir.canonicalize()?;
    let config_path = legacy_data_dir.join("config.json");
    let desktop_path = legacy_data_dir.join("desktop.json");
    if !config_path.is_file() || !desktop_path.is_file() {
        return Ok(false);
    }
    ensure_regular_file(&config_path)?;
    ensure_regular_file(&desktop_path)?;
    ensure!(
        fs::metadata(&config_path)?.len() <= MAX_LEGACY_CONFIG_BYTES
            && fs::metadata(&desktop_path)?.len() <= MAX_LEGACY_CONFIG_BYTES,
        "旧桌面配置文件过大"
    );

    let config_bytes = fs::read(&config_path)?;
    let desktop_bytes = fs::read(&desktop_path)?;
    let config: Value =
        serde_json::from_slice(&config_bytes).context("旧 Gateway config.json 无效")?;
    let desktop: Value =
        serde_json::from_slice(&desktop_bytes).context("旧桌面 desktop.json 无效")?;
    let auth = config
        .get("auth")
        .and_then(Value::as_object)
        .context("旧 Gateway 缺少认证配置")?;
    if auth.get("mode").and_then(Value::as_str) != Some("password")
        || auth.get("algorithm").and_then(Value::as_str) != Some("pbkdf2-sha256")
        || auth.get("iterations").and_then(Value::as_u64) != Some(600_000)
    {
        return Ok(false);
    }

    let home = absolute_path(desktop.get("codexHome"), "旧 Codex 目录")?;
    let port = desktop
        .get("port")
        .and_then(Value::as_u64)
        .context("旧端口无效")
        .and_then(|value| u16::try_from(value).context("旧端口超出范围"))?;
    let lan = desktop.get("lan").and_then(Value::as_bool).unwrap_or(false);
    let lan_interfaces = read_interfaces(desktop.get("lanInterfaces"))?;
    let language = read_language(&legacy_data_dir)?;
    let username = bounded_text(auth.get("username"), 200, "旧用户名")?;
    let session_hours = auth
        .get("sessionHours")
        .and_then(Value::as_u64)
        .context("旧会话时长无效")
        .and_then(|value| u16::try_from(value).context("旧会话时长超出范围"))?;
    let salt = bounded_hex(auth.get("salt"), 32, "旧认证 salt")?;
    let hash = bounded_hex(auth.get("hash"), 64, "旧认证摘要")?;
    let profile = Profile::from_legacy_hash(LegacyProfile {
        home,
        port,
        lan,
        lan_interfaces,
        language,
        username,
        session_hours,
        salt,
        hash,
    })?;
    ensure!(
        fs::read(&config_path)? == config_bytes && fs::read(&desktop_path)? == desktop_bytes,
        "旧桌面配置在迁移期间发生变化，请关闭旧版 Bridge 后重试"
    );
    directory.save(&profile)?;

    let migration = json!({
        "formatVersion": 1,
        "source": legacy_data_dir,
        "migratedAt": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        "files": [file_record(&config_path, &config_bytes)?, file_record(&desktop_path, &desktop_bytes)?],
        "scope": ["codexHome", "port", "lan", "lanInterfaces", "language", "authIdentity"]
    });
    replace(
        &directory.root().join(MIGRATION_FILE),
        &serde_json::to_vec_pretty(&migration)?,
    )?;
    Ok(true)
}

fn ensure_regular_file(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "拒绝链接旧资料文件：{}",
        path.display()
    );
    Ok(())
}

fn absolute_path(value: Option<&Value>, label: &str) -> Result<PathBuf> {
    let value = value
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("{label}"))?;
    let path = PathBuf::from(value);
    ensure!(
        path.is_absolute() && !value.chars().any(char::is_control),
        "{label} 无效"
    );
    Ok(path)
}

fn bounded_text(value: Option<&Value>, limit: usize, label: &str) -> Result<String> {
    let value = value
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("{label}"))?;
    ensure!(
        !value.is_empty() && value.chars().count() <= limit && !value.chars().any(char::is_control),
        "{label} 无效"
    );
    Ok(value.to_owned())
}

fn bounded_hex(value: Option<&Value>, chars: usize, label: &str) -> Result<String> {
    let value = bounded_text(value, chars, label)?;
    ensure!(
        value.len() == chars && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{label} 无效"
    );
    Ok(value.to_ascii_lowercase())
}

fn read_interfaces(value: Option<&Value>) -> Result<Option<Vec<Ipv4Addr>>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let values = value.as_array().context("旧局域网地址无效")?;
    if values.is_empty() {
        return Ok(None);
    }
    let mut interfaces = Vec::new();
    for value in values {
        let text = value.as_str().context("旧局域网地址无效")?;
        let address: Ipv4Addr = text.parse().context("旧局域网地址无效")?;
        ensure!(address.is_private(), "旧局域网地址必须是私网地址");
        if !interfaces.contains(&address) {
            interfaces.push(address);
        }
    }
    Ok(Some(interfaces))
}

fn read_language(root: &Path) -> Result<String> {
    let path = root.join("ui-language.json");
    if !path.is_file() {
        return Ok("zh-CN".into());
    }
    ensure_regular_file(&path)?;
    let value: Value = serde_json::from_slice(&fs::read(path)?)?;
    Ok(match value.get("language").and_then(Value::as_str) {
        Some("en") => "en".into(),
        _ => "zh-CN".into(),
    })
}

fn file_record(path: &Path, bytes: &[u8]) -> Result<Value> {
    let mut digest = Sha256::new();
    digest.update(bytes);
    Ok(
        json!({"name": path.file_name().and_then(|name| name.to_str()).context("旧资料文件名无效")?, "size": bytes.len(), "sha256": hex::encode(digest.finalize())}),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

fn file_identity(metadata: &fs::Metadata) -> FileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn legacy(root: &Path, mode: &str) -> Result<()> {
        fs::create_dir_all(root)?;
        let codex_home = root.join("codex");
        fs::create_dir_all(&codex_home)?;
        let auth_profile = serde_json::to_value(Profile::new(
            codex_home.clone(),
            8787,
            "a-long-legacy-test-password",
        )?)?;
        let auth = auth_profile
            .as_object()
            .context("test auth profile invalid")?;
        fs::write(
            root.join("config.json"),
            serde_json::to_vec(&json!({
                "auth":{"mode":mode,"username":auth["username"],"algorithm":"pbkdf2-sha256","iterations":600000,"salt":auth["salt"],"hash":auth["hash"],"sessionHours":0}
            }))?,
        )?;
        fs::write(
            root.join("desktop.json"),
            serde_json::to_vec(
                &json!({"codexHome":codex_home,"port":8787,"lan":true,"lanInterfaces":["192.168.1.5"]}),
            )?,
        )?;
        fs::write(root.join("ui-language.json"), br#"{"language":"en"}"#)?;
        Ok(())
    }

    #[test]
    fn resolves_only_a_verified_absolute_legacy_location() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config_root = root.path().join("config");
        fs::create_dir_all(&config_root)?;
        assert_eq!(legacy_data_dir_from_config_root(&config_root)?, None);

        let legacy_root = root.path().join("legacy data");
        fs::create_dir(&legacy_root)?;
        let location_dir = config_root.join("codex-mobile-bridge-desktop");
        fs::create_dir(&location_dir)?;
        let location = location_dir.join("bridge-location.json");
        fs::write(
            &location,
            serde_json::to_vec(&json!({"dataDir":legacy_root}))?,
        )?;
        assert_eq!(
            legacy_data_dir_from_config_root(&config_root)?,
            Some(legacy_root.canonicalize()?)
        );

        fs::write(&location, br#"{"dataDir":"relative/gateway"}"#)?;
        assert!(legacy_data_dir_from_config_root(&config_root).is_err());
        fs::write(&location, b"{")?;
        assert!(legacy_data_dir_from_config_root(&config_root).is_err());
        fs::write(
            &location,
            serde_json::to_vec(&json!({"dataDir":root.path().join("missing")}))?,
        )?;
        assert!(legacy_data_dir_from_config_root(&config_root).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_legacy_location_pointers_and_targets() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let config_root = root.path().join("config");
        let location_dir = config_root.join("codex-mobile-bridge-desktop");
        fs::create_dir_all(&location_dir)?;
        let location = location_dir.join("bridge-location.json");
        let target = root.path().join("legacy");
        fs::create_dir(&target)?;
        fs::write(&location, serde_json::to_vec(&json!({"dataDir":target}))?)?;
        let linked_pointer = root.path().join("linked-bridge-location.json");
        symlink(&location, &linked_pointer)?;
        let linked_root = root.path().join("linked-config");
        fs::create_dir(&linked_root)?;
        fs::create_dir(linked_root.join("codex-mobile-bridge-desktop"))?;
        symlink(
            &linked_pointer,
            linked_root
                .join("codex-mobile-bridge-desktop")
                .join("bridge-location.json"),
        )?;
        assert!(legacy_data_dir_from_config_root(&linked_root).is_err());

        let linked_directory_root = root.path().join("linked-directory-config");
        fs::create_dir(&linked_directory_root)?;
        symlink(
            &location_dir,
            linked_directory_root.join("codex-mobile-bridge-desktop"),
        )?;
        assert!(legacy_data_dir_from_config_root(&linked_directory_root).is_err());

        let linked_target = root.path().join("linked-legacy");
        symlink(&target, &linked_target)?;
        fs::write(
            &location,
            serde_json::to_vec(&json!({"dataDir":linked_target}))?,
        )?;
        assert!(legacy_data_dir_from_config_root(&config_root).is_err());
        Ok(())
    }

    #[test]
    fn migrates_only_safe_profile_fields_and_keeps_legacy_files() -> Result<()> {
        let root = tempfile::tempdir()?;
        let legacy_root = root.path().join("legacy");
        legacy(&legacy_root, "password")?;
        let new_root = root.path().join("rust");
        let directory = Directory::open(&new_root)?;
        assert!(migrate_legacy_profile(&directory, &legacy_root)?);
        let profile = directory.read()?;
        assert_eq!(profile.codex_home, legacy_root.join("codex"));
        assert_eq!(profile.language, "en");
        assert_eq!(profile.session_hours, 0);
        assert!(profile.lan);
        assert!(profile.verify("admin", "a-long-legacy-test-password"));
        assert!(legacy_root.join("config.json").is_file());
        assert!(new_root.join(MIGRATION_FILE).is_file());
        assert!(!new_root.join("config.json").exists());
        assert!(!migrate_legacy_profile(&directory, &legacy_root)?);
        Ok(())
    }

    #[test]
    fn refuses_non_password_legacy_auth_without_writing_profile() -> Result<()> {
        let root = tempfile::tempdir()?;
        let legacy_root = root.path().join("legacy");
        legacy(&legacy_root, "none")?;
        let directory = Directory::open(root.path().join("rust"))?;
        assert!(!migrate_legacy_profile(&directory, &legacy_root)?);
        assert!(!directory.configured());
        Ok(())
    }
}
