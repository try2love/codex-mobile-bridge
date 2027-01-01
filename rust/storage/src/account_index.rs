use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

const MAX_INDEX_BYTES: u64 = 1024 * 1024;
const MAX_ROWS: usize = 1_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LegacyAccountRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub saved: bool,
    pub read_only: bool,
    #[serde(skip, default)]
    pub access_management: LegacyAccountManagement,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LegacyAccountManagement {
    #[default]
    Auto,
    External,
    Unknown,
}

fn index_value(accounts_dir: &Path) -> Result<Value> {
    let Some(accounts_dir) = validate_directory(accounts_dir)? else {
        return Ok(Value::Null);
    };
    let index_path = accounts_dir.join("index.json");
    let metadata = match fs::symlink_metadata(&index_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(error) => return Err(error).context("无法读取旧账号索引"),
    };
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "拒绝链接或非普通旧账号索引"
    );
    ensure!(metadata.len() <= MAX_INDEX_BYTES, "旧账号索引超过大小限制");
    let before = file_identity(&metadata);
    let file = OpenOptions::new()
        .read(true)
        .open(&index_path)
        .context("无法打开旧账号索引")?;
    let opened = file.metadata().context("无法读取旧账号索引元数据")?;
    ensure!(
        opened.is_file() && !opened.file_type().is_symlink() && opened.len() <= MAX_INDEX_BYTES,
        "旧账号索引不是受支持的普通文件"
    );
    let bytes = read_bounded(&file, opened.len())?;
    let after_metadata = fs::symlink_metadata(&index_path).context("旧账号索引已消失")?;
    ensure!(
        !after_metadata.file_type().is_symlink()
            && after_metadata.is_file()
            && file_identity(&after_metadata) == before
            && file_identity(&opened) == before,
        "旧账号索引在读取期间发生变化"
    );
    crate::unique_json_object(std::str::from_utf8(&bytes)?).context("旧账号索引格式无效")?;
    let value: Value = serde_json::from_slice(&bytes).context("旧账号索引格式无效")?;
    Ok(value)
}

fn management(value: &Value) -> LegacyAccountManagement {
    match value.get("accessManagement") {
        None => LegacyAccountManagement::Auto,
        Some(Value::String(mode)) if mode == "auto" => LegacyAccountManagement::Auto,
        Some(Value::String(mode)) if mode == "external" => LegacyAccountManagement::External,
        Some(_) => LegacyAccountManagement::Unknown,
    }
}

#[cfg(windows)]
pub fn read_legacy_codex_application(accounts_dir: &Path) -> Result<Option<String>> {
    let index = index_value(accounts_dir)?;
    if index["desktopExecutableSource"] == "scan" {
        return Ok(None);
    }
    match &index["desktopExecutable"] {
        Value::Null => Ok(None),
        Value::String(path) => Ok(Some(path.clone())),
        _ => anyhow::bail!("旧账号索引中的桌面程序路径无效"),
    }
}

// Management applies to the entire entry, even when there are no saved rows.
#[cfg(windows)]
pub fn read_legacy_account_management(accounts_dir: &Path) -> Result<LegacyAccountManagement> {
    Ok(management(&index_value(accounts_dir)?))
}

pub fn read_legacy_account_index(accounts_dir: &Path) -> Result<Vec<LegacyAccountRow>> {
    let value = index_value(accounts_dir)?;
    let access_management = management(&value);
    let rows: &[Value] = value
        .get("accounts")
        .map(|value| value.as_array().context("旧账号列表格式无效"))
        .transpose()?
        .map_or(&[][..], Vec::as_slice);
    ensure!(rows.len() <= MAX_ROWS, "旧账号列表超过数量限制");
    rows.iter()
        .map(|row| parse_row(row, access_management))
        .collect()
}

fn validate_directory(path: &Path) -> Result<Option<PathBuf>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "拒绝链接或非普通旧账号目录"
            );
            Ok(Some(path.to_path_buf()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("无法读取旧账号目录"),
    }
}

fn read_bounded(file: &File, size: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let capacity = usize::try_from(size).context("旧账号索引大小无效")?;
    let mut bytes = Vec::with_capacity(capacity);
    file.take(MAX_INDEX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_INDEX_BYTES,
        "旧账号索引超过大小限制"
    );
    Ok(bytes)
}

fn parse_row(
    value: &Value,
    access_management: LegacyAccountManagement,
) -> Result<LegacyAccountRow> {
    let object = value.as_object().context("旧账号记录格式无效")?;
    let id = bounded_text(object.get("id"), 32, "旧账号标识")?;
    ensure!(
        id.len() == 32
            && id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
        "旧账号标识无效"
    );
    let kind = bounded_text(object.get("kind"), 32, "旧账号类型")?;
    ensure!(matches!(kind.as_str(), "chatgpt" | "api"), "旧账号类型无效");
    let name = bounded_text(object.get("name"), 320, "旧账号名称")?;
    ensure!(!name.trim().is_empty(), "旧账号名称无效");
    Ok(LegacyAccountRow {
        id,
        name,
        kind,
        email: optional_text(object.get("email"), 320, "旧账号邮箱")?,
        plan_type: optional_text(object.get("planType"), 64, "旧账号套餐")?,
        model: optional_text(object.get("model"), 320, "旧账号模型")?,
        saved: true,
        read_only: true,
        access_management,
    })
}

fn bounded_text(value: Option<&Value>, max_chars: usize, label: &str) -> Result<String> {
    let value = value
        .and_then(Value::as_str)
        .with_context(|| format!("{label}无效"))?;
    ensure!(
        !value.is_empty()
            && value.chars().count() <= max_chars
            && !value.chars().any(char::is_control),
        "{label}无效"
    );
    Ok(value.to_owned())
}

fn optional_text(value: Option<&Value>, max_chars: usize, label: &str) -> Result<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    bounded_text(Some(value), max_chars, label).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
    modified: Option<std::time::SystemTime>,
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

    fn write_index(root: &Path, value: Value) -> PathBuf {
        let accounts = root.join("accounts");
        fs::create_dir_all(&accounts).unwrap();
        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        accounts
    }

    #[test]
    fn projects_only_bounded_metadata_and_never_secrets() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_index(
            root.path(),
            serde_json::json!({"activeId":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","accounts":[{
                "id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"api","name":"Magpie",
                "email":"person@example.test","planType":"plus","model":"route/模型",
                "baseUrl":"https://private.invalid","apiKey":"secret","token":"secret"
            }]}),
        );
        let rows = read_legacy_account_index(&accounts)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "api");
        assert!(rows[0].read_only);
        let serialized = serde_json::to_string(&rows)?;
        assert!(!serialized.contains("secret"));
        assert!(!serialized.contains("private.invalid"));
        Ok(())
    }

    #[test]
    fn missing_index_is_empty_and_malformed_rows_fail_closed() -> Result<()> {
        let root = tempfile::tempdir()?;
        assert!(read_legacy_account_index(&root.path().join("accounts"))?.is_empty());
        let accounts = write_index(root.path(), serde_json::json!({"accounts":[{"id":"bad"}]}));
        assert!(read_legacy_account_index(&accounts).is_err());
        Ok(())
    }

    #[test]
    fn reads_legacy_access_management_without_serializing_it_to_account_rows() -> Result<()> {
        let root = tempfile::tempdir()?;
        let id = "a".repeat(32);
        for (mode, expected) in [
            (None, LegacyAccountManagement::Auto),
            (Some("auto"), LegacyAccountManagement::Auto),
            (Some("external"), LegacyAccountManagement::External),
            (Some("unknown"), LegacyAccountManagement::Unknown),
        ] {
            let mut index =
                serde_json::json!({"accounts":[{"id":id,"kind":"api","name":"Fixture"}]});
            if let Some(mode) = mode {
                index["accessManagement"] = serde_json::json!(mode);
            }
            let accounts = write_index(root.path(), index);
            let rows = read_legacy_account_index(&accounts)?;
            assert_eq!(rows[0].access_management, expected);
            assert!(!serde_json::to_string(&rows)?.contains("accessManagement"));
        }
        Ok(())
    }

    #[test]
    fn rejects_oversized_indexes_and_too_many_rows() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = root.path().join("accounts");
        fs::create_dir_all(&accounts)?;
        fs::write(
            accounts.join("index.json"),
            vec![b'x'; (MAX_INDEX_BYTES + 1) as usize],
        )?;
        assert!(read_legacy_account_index(&accounts).is_err());
        let rows = (0..=MAX_ROWS)
            .map(|index| serde_json::json!({"id":format!("{index:032x}"),"kind":"api","name":"x"}))
            .collect::<Vec<_>>();
        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&serde_json::json!({"accounts":rows}))?,
        )?;
        assert!(read_legacy_account_index(&accounts).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_directory_and_index() -> Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        fs::create_dir_all(&target)?;
        fs::write(target.join("index.json"), br#"{"accounts":[]}"#)?;
        let linked = root.path().join("accounts");
        symlink(&target, &linked)?;
        assert!(read_legacy_account_index(&linked).is_err());
        let regular = root.path().join("regular");
        fs::create_dir_all(&regular)?;
        symlink(target.join("index.json"), regular.join("index.json"))?;
        assert!(read_legacy_account_index(&regular).is_err());
        Ok(())
    }
}
