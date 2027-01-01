//! Read only the two settings used by the local desktop integration. Retired
//! JSON exports can outlive the active account and are never a live registry.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{io::ErrorKind, path::Path, time::Duration};

const DATABASE: &str = ".codex-global-state.sqlite";
const MAX_SETTING_BYTES: usize = 8 * 1024 * 1024;

fn regular_file(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        metadata => {
            let metadata = metadata?;
            ensure!(
                metadata.is_file() && !metadata.is_symlink() && path.canonicalize()? == path,
                "invalid Codex database path"
            );
            Ok(true)
        }
    }
}

pub(super) fn open_read_only(
    home: &Path,
    name: &str,
    timeout: Duration,
) -> Result<Option<Connection>> {
    let path = home.join(name);
    if !regular_file(&path)? {
        return Ok(None);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        regular_file(&home.join(format!("{name}{suffix}")))?;
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(timeout)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    Ok(Some(db))
}

pub(super) fn read_setting(home: &Path, key: &str) -> Result<Option<Value>> {
    let Some(db) = open_read_only(home, DATABASE, Duration::from_millis(500))? else {
        return Ok(None);
    };
    let mut query =
        db.prepare("SELECT value FROM settings WHERE scope='global' AND key=?1 LIMIT 2")?;
    let mut rows = query.query([key])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let raw = row.get_ref(0)?.as_str()?;
    ensure!(raw.len() <= MAX_SETTING_BYTES, "Codex setting too large");
    let value = serde_json::from_str(raw).context("invalid Codex global setting")?;
    ensure!(rows.next()?.is_none(), "ambiguous Codex global setting");
    Ok(Some(value))
}
