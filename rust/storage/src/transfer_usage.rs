use crate::Directory;
use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const BUSY_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub struct TransferUsageRecord {
    pub owner: String,
    pub provider: String,
    pub host: String,
    pub session_id: String,
    pub title: String,
    pub bytes: u64,
    pub method: String,
    pub host_label: String,
    pub reused_bytes: u64,
}

pub struct TransferUsageStore {
    path: PathBuf,
    connection: Mutex<Option<Connection>>,
}

impl TransferUsageStore {
    pub fn open(directory: &Directory) -> Result<Self> {
        let path = directory.root().join("session-transfer.sqlite3");
        validate_database_path(&path)?;
        let store = Self {
            path,
            connection: Mutex::new(None),
        };
        if store.path.exists() {
            let mut connection = store
                .connection
                .lock()
                .map_err(|_| anyhow!("传输用量数据库锁已损坏"))?;
            store.ensure_connection(&mut connection)?;
        }
        Ok(store)
    }

    pub fn summary(&self, owner: &str) -> Result<Value> {
        validate_owner(owner)?;
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow!("传输用量数据库锁已损坏"))?;
        if connection.is_none() && !self.path.exists() {
            return Ok(empty_summary());
        }
        self.ensure_connection(&mut connection)?;
        let connection = connection.as_ref().context("传输用量数据库未打开")?;
        let mut statement = connection
            .prepare(
                "SELECT provider, host, session, title, bytes, method, host_label, reused_bytes
                 FROM usage WHERE login = ?1
                 ORDER BY bytes DESC, provider, host, session",
            )
            .context("无法读取传输用量")?;
        let rows = statement
            .query_map([owner], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })
            .context("无法枚举传输用量")?;
        let mut sessions = Vec::new();
        let mut total_bytes = 0i64;
        let mut total_reused_bytes = 0i64;
        for row in rows {
            let (provider, host, session_id, title, bytes, method, host_label, reused_bytes) =
                row.context("传输用量记录无效")?;
            ensure!(bytes >= 0 && reused_bytes >= 0, "传输用量记录无效");
            total_bytes = total_bytes
                .checked_add(bytes)
                .context("传输用量总量超出限制")?;
            total_reused_bytes = total_reused_bytes
                .checked_add(reused_bytes)
                .context("缓存复用总量超出限制")?;
            let mut entry = json!({
                "provider": provider,
                "host": host,
                "sessionId": session_id,
                "bytes": bytes,
                "reusedBytes": reused_bytes,
            });
            if let Some(title) = title {
                entry["title"] = json!(title);
            }
            if let Some(method) = method {
                entry["method"] = json!(method);
            }
            if let Some(host_label) = host_label {
                entry["hostLabel"] = json!(host_label);
            }
            sessions.push(entry);
        }
        Ok(json!({
            "totalBytes": total_bytes,
            "totalReusedBytes": total_reused_bytes,
            "sessions": sessions,
        }))
    }

    pub fn record(&self, record: &TransferUsageRecord) -> Result<()> {
        validate_owner(&record.owner)?;
        ensure!(record.bytes <= i64::MAX as u64, "传输用量超出限制");
        ensure!(
            record.reused_bytes <= i64::MAX as u64,
            "缓存复用用量超出限制"
        );
        if record.bytes == 0 {
            return Ok(());
        }
        let provider = truncate(&record.provider, 80);
        let host = truncate(&record.host, 512);
        let session_id = truncate(&record.session_id, 200);
        let title = truncate(&record.title, 200);
        let method = truncate(&record.method, 20);
        let host_label = truncate(&record.host_label, 160);
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow!("传输用量数据库锁已损坏"))?;
        self.ensure_connection(&mut connection)?;
        let transaction = connection
            .as_mut()
            .context("传输用量数据库未打开")?
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .context("无法开始传输用量事务")?;
        transaction
            .execute(
                "INSERT INTO usage(login, provider, host, session, title, bytes, method, host_label, reused_bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(login, provider, host, session) DO UPDATE SET
                    bytes = usage.bytes + excluded.bytes,
                    reused_bytes = usage.reused_bytes + excluded.reused_bytes,
                    title = coalesce(nullif(excluded.title, ''), usage.title),
                    method = coalesce(nullif(excluded.method, ''), usage.method),
                    host_label = coalesce(nullif(excluded.host_label, ''), usage.host_label)",
                (
                    &record.owner,
                    provider,
                    host,
                    session_id,
                    title,
                    record.bytes as i64,
                    method,
                    host_label,
                    record.reused_bytes as i64,
                ),
            )
            .context("无法累计传输用量")?;
        transaction.commit().context("无法提交传输用量")
    }

    pub fn discard(&self, owner: &str) -> Result<()> {
        validate_owner(owner)?;
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| anyhow!("传输用量数据库锁已损坏"))?;
        if connection.is_none() && !self.path.exists() {
            return Ok(());
        }
        self.ensure_connection(&mut connection)?;
        connection
            .as_mut()
            .context("传输用量数据库未打开")?
            .execute("DELETE FROM usage WHERE login = ?1", [owner])
            .context("无法清理传输用量")?;
        Ok(())
    }

    fn ensure_connection(&self, connection: &mut Option<Connection>) -> Result<()> {
        if connection.is_some() {
            return Ok(());
        }
        validate_database_path(&self.path)?;
        let opened = Connection::open(&self.path).context("无法打开传输用量数据库")?;
        validate_database_path(&self.path)?;
        opened
            .busy_timeout(BUSY_TIMEOUT)
            .context("无法设置传输用量数据库等待时间")?;
        opened
            .pragma_update(None, "journal_mode", "WAL")
            .context("无法启用传输用量数据库 WAL")?;
        opened
            .pragma_update(None, "synchronous", "NORMAL")
            .context("无法设置传输用量数据库同步级别")?;
        set_private_permissions(&self.path)?;
        initialize_schema(&opened)?;
        *connection = Some(opened);
        Ok(())
    }
}

fn empty_summary() -> Value {
    json!({"totalBytes":0,"totalReusedBytes":0,"sessions":[]})
}

fn validate_owner(owner: &str) -> Result<()> {
    ensure!(
        owner.len() == 64 && owner.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "登录设备标识无效"
    );
    Ok(())
}

fn truncate(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn validate_database_path(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "传输用量数据库路径不是普通文件"
            );
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("无法读取传输用量数据库元数据"),
    }
}

fn initialize_schema(connection: &Connection) -> Result<()> {
    let user_tables = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(
        user_tables.is_empty() || user_tables == ["usage"],
        "传输用量数据库包含未知表结构"
    );
    if user_tables.is_empty() {
        connection.execute_batch(
            "CREATE TABLE usage (
                login TEXT NOT NULL,
                provider TEXT NOT NULL,
                host TEXT NOT NULL,
                session TEXT NOT NULL,
                title TEXT,
                bytes INTEGER NOT NULL,
                method TEXT,
                host_label TEXT,
                reused_bytes INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(login, provider, host, session)
            );",
        )?;
    } else {
        let columns = connection
            .prepare("PRAGMA table_info(usage)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for required in ["login", "provider", "host", "session", "title", "bytes"] {
            ensure!(
                columns.iter().any(|column| column == required),
                "传输用量数据库表结构不匹配"
            );
        }
        let transaction = connection.unchecked_transaction()?;
        for (column, definition) in [
            ("method", "TEXT"),
            ("host_label", "TEXT"),
            ("reused_bytes", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !columns.iter().any(|candidate| candidate == column) {
                transaction.execute_batch(&format!(
                    "ALTER TABLE usage ADD COLUMN {column} {definition};"
                ))?;
            }
        }
        transaction.commit()?;
    }
    let indexes = connection
        .prepare("PRAGMA index_list(usage)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(!indexes.is_empty(), "传输用量数据库缺少主键");
    Ok(())
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .context("无法限制传输用量数据库权限")?;
    ensure!(
        fs::metadata(path)?.permissions().mode() & 0o777 == 0o600,
        "传输用量数据库权限过宽"
    );
    Ok(())
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn directory() -> Result<(tempfile::TempDir, Directory)> {
        let root = tempdir()?;
        let directory = Directory::open(root.path().join("gateway"))?;
        Ok((root, directory))
    }

    fn record(owner: &str, bytes: u64, reused_bytes: u64) -> TransferUsageRecord {
        TransferUsageRecord {
            owner: owner.into(),
            provider: "codex".into(),
            host: "local".into(),
            session_id: "thread-1".into(),
            title: "Chat".into(),
            bytes,
            method: "cli".into(),
            host_label: "This PC".into(),
            reused_bytes,
        }
    }

    #[test]
    fn records_are_aggregated_by_owner_and_session_and_survive_reopen() -> Result<()> {
        let (_root, directory) = directory()?;
        let owner = "a".repeat(64);
        let other = "b".repeat(64);
        let store = TransferUsageStore::open(&directory)?;
        store.record(&record(&owner, 20, 3))?;
        let mut second = record(&owner, 4, 2);
        second.title.clear();
        second.method.clear();
        second.host_label.clear();
        store.record(&second)?;
        store.record(&record(&other, 100, 0))?;

        let summary = store.summary(&owner)?;
        assert_eq!(summary["totalBytes"], 24);
        assert_eq!(summary["totalReusedBytes"], 5);
        assert_eq!(summary["sessions"][0]["title"], "Chat");
        assert_eq!(summary["sessions"][0]["hostLabel"], "This PC");
        assert_eq!(store.summary(&other)?["totalBytes"], 100);
        drop(store);

        let reopened = TransferUsageStore::open(&directory)?;
        assert_eq!(reopened.summary(&owner)?["totalBytes"], 24);
        reopened.discard(&owner)?;
        assert_eq!(reopened.summary(&owner)?["sessions"], json!([]));
        assert_eq!(reopened.summary(&other)?["totalBytes"], 100);
        Ok(())
    }

    #[test]
    fn upgrades_the_existing_python_schema_without_losing_rows() -> Result<()> {
        let (_root, directory) = directory()?;
        let path = directory.root().join("session-transfer.sqlite3");
        let connection = Connection::open(&path)?;
        connection.execute_batch(
            "CREATE TABLE usage (login TEXT, provider TEXT, host TEXT, session TEXT, title TEXT,
                bytes INTEGER NOT NULL, PRIMARY KEY(login, provider, host, session));
             INSERT INTO usage VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'codex', 'ssh-host', 'thread-2', 'Existing', 77);",
        )?;
        drop(connection);

        let store = TransferUsageStore::open(&directory)?;
        let owner = "a".repeat(64);
        let summary = store.summary(&owner)?;
        assert_eq!(summary["totalBytes"], 77);
        assert_eq!(summary["sessions"][0]["reusedBytes"], 0);
        assert!(summary["sessions"][0].get("method").is_none());
        let mut next = record(&owner, 8, 4);
        next.host = "ssh-host".into();
        next.session_id = "thread-2".into();
        next.title = "Renamed".into();
        store.record(&next)?;
        let summary = store.summary(&owner)?;
        assert_eq!(summary["totalBytes"], 85);
        assert_eq!(summary["totalReusedBytes"], 4);
        assert_eq!(summary["sessions"][0]["title"], "Renamed");
        Ok(())
    }

    #[test]
    fn rejects_invalid_owners_and_symlinked_database_paths() -> Result<()> {
        let (_root, directory) = directory()?;
        let store = TransferUsageStore::open(&directory)?;
        assert!(store.summary("not-an-owner").is_err());
        store
            .record(&record("bad", 1, 0))
            .expect_err("invalid owner must fail");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let target = directory.root().join("target.sqlite3");
            Connection::open(&target)?;
            symlink(&target, directory.root().join("session-transfer.sqlite3"))?;
            assert!(TransferUsageStore::open(&directory).is_err());
        }
        Ok(())
    }
}
