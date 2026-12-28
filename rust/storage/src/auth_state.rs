use crate::Directory;
use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

const SCHEMA_VERSION: i64 = 1;
const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub struct AuthStateStore {
    connection: Mutex<Connection>,
}

impl AuthStateStore {
    pub fn open(directory: &Directory) -> Result<Self> {
        let path = directory.root().join("auth-state.sqlite3");
        validate_database_path(&path)?;
        let connection = Connection::open(&path).context("无法打开认证状态数据库")?;
        validate_database_path(&path)?;
        connection
            .busy_timeout(BUSY_TIMEOUT)
            .context("无法设置认证数据库等待时间")?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .context("无法启用认证数据库 WAL")?;
        connection
            .pragma_update(None, "synchronous", "FULL")
            .context("无法启用认证数据库完整同步")?;
        set_private_permissions(&path)?;
        initialize_schema(&connection)?;

        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn load(&self) -> Result<Option<Vec<u8>>> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| anyhow!("认证数据库锁已损坏"))?;
        let payload = connection
            .query_row("SELECT payload FROM auth_state WHERE id = 1", [], |row| {
                row.get::<_, Vec<u8>>(0)
            })
            .optional()
            .context("无法读取认证状态")?;
        if let Some(payload) = &payload {
            ensure!(payload.len() <= MAX_PAYLOAD_BYTES, "认证状态超出大小限制");
        }
        Ok(payload)
    }

    pub fn save(&self, payload: &[u8]) -> Result<()> {
        ensure!(payload.len() <= MAX_PAYLOAD_BYTES, "认证状态超出大小限制");
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow!("认证数据库锁已损坏"))?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .context("无法开始认证状态事务")?;
        transaction
            .execute(
                "INSERT INTO auth_state (id, payload) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
                [payload],
            )
            .context("无法写入认证状态")?;
        transaction.commit().context("无法提交认证状态")
    }
}

fn validate_database_path(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "认证数据库路径不是普通文件"
            );
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("无法读取认证数据库路径元数据"),
    }
}

fn initialize_schema(connection: &Connection) -> Result<()> {
    let version = connection
        .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .context("无法读取认证数据库版本")?;
    match version {
        0 => {
            let tables = connection.query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get::<_, i64>(0),
            )?;
            ensure!(tables == 0, "认证数据库包含未声明的表结构");
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(
                "CREATE TABLE auth_state (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    payload BLOB NOT NULL CHECK (length(payload) <= 1048576)
                );
                PRAGMA user_version = 1;",
            )?;
            transaction.commit()?;
        }
        SCHEMA_VERSION => {
            let statement = connection
                .prepare("SELECT payload FROM auth_state LIMIT 0")
                .context("认证数据库表结构不匹配")?;
            ensure!(statement.column_count() == 1, "认证数据库表结构不匹配");
        }
        _ => anyhow::bail!("不支持的认证数据库版本: {version}"),
    }
    Ok(())
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .context("无法限制认证数据库文件权限")?;
    let permissions = fs::metadata(path)?.permissions().mode();
    ensure!(permissions & 0o077 == 0, "认证数据库必须仅允许当前用户访问");
    Ok(())
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Directory;

    fn directory(path: &Path) -> Result<Directory> {
        Directory::open(path)
    }

    #[test]
    fn persists_a_single_state_blob_across_reopen() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = directory(&root.path().join("data"))?;
        {
            let store = AuthStateStore::open(&directory)?;
            assert_eq!(store.load()?, None);
            store.save(b"authenticated-state")?;
            assert_eq!(store.load()?.as_deref(), Some(&b"authenticated-state"[..]));
        }
        let reopened = AuthStateStore::open(&directory)?;
        assert_eq!(
            reopened.load()?.as_deref(),
            Some(&b"authenticated-state"[..])
        );
        Ok(())
    }

    #[test]
    fn rejects_unknown_schema_versions_and_unversioned_tables() -> Result<()> {
        let root = tempfile::tempdir()?;
        let unknown = directory(&root.path().join("unknown"))?;
        let path = unknown.root().join("auth-state.sqlite3");
        let connection = Connection::open(&path)?;
        connection.pragma_update(None, "user_version", 99)?;
        drop(connection);
        assert!(AuthStateStore::open(&unknown).is_err());

        let unversioned = directory(&root.path().join("unversioned"))?;
        let connection = Connection::open(unversioned.root().join("auth-state.sqlite3"))?;
        connection.execute("CREATE TABLE unexpected (value TEXT)", [])?;
        drop(connection);
        assert!(AuthStateStore::open(&unversioned).is_err());
        Ok(())
    }

    #[test]
    fn rejects_corrupt_database_and_non_regular_path() -> Result<()> {
        let root = tempfile::tempdir()?;
        let corrupt = directory(&root.path().join("corrupt"))?;
        fs::write(
            corrupt.root().join("auth-state.sqlite3"),
            b"not a sqlite database",
        )?;
        assert!(AuthStateStore::open(&corrupt).is_err());

        let non_regular = directory(&root.path().join("non-regular"))?;
        fs::create_dir(non_regular.root().join("auth-state.sqlite3"))?;
        assert!(AuthStateStore::open(&non_regular).is_err());
        Ok(())
    }

    #[test]
    fn rejects_oversized_payloads_without_replacing_previous_state() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = directory(&root.path().join("data"))?;
        let store = AuthStateStore::open(&directory)?;
        store.save(b"valid")?;
        assert!(store.save(&vec![0; MAX_PAYLOAD_BYTES + 1]).is_err());
        assert_eq!(store.load()?.as_deref(), Some(&b"valid"[..]));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn database_file_is_owner_only() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir()?;
        let directory = directory(&root.path().join("data"))?;
        AuthStateStore::open(&directory)?;
        let mode = fs::metadata(directory.root().join("auth-state.sqlite3"))?
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_database_path() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let target = root.path().join("outside.sqlite3");
        let connection = Connection::open(&target)?;
        connection.execute(
            "CREATE TABLE auth_state (id INTEGER PRIMARY KEY, payload BLOB NOT NULL)",
            [],
        )?;
        drop(connection);
        let directory = directory(&root.path().join("data"))?;
        symlink(&target, directory.root().join("auth-state.sqlite3"))?;
        assert!(AuthStateStore::open(&directory).is_err());
        Ok(())
    }
}
