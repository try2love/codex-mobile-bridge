use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

const HOSTS_KEY: &str = "codex-managed-remote-connections";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManagedSshHost {
    pub host_id: String,
    pub alias: String,
    pub display_name: String,
}

pub fn load(home: &Path) -> Result<Vec<ManagedSshHost>> {
    ensure!(home.is_absolute(), "Codex home must be absolute");
    let database = home.join(".codex-global-state.sqlite");
    let state = match file_state(&database)? {
        FileState::Present => load_database(&database)?,
        FileState::Missing => load_legacy_state(&home.join(".codex-global-state.json"))?,
    };
    Ok(managed_hosts(state))
}

enum FileState {
    Missing,
    Present,
}

fn file_state(path: &Path) -> Result<FileState> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "Codex global state database is not a regular file"
            );
            Ok(FileState::Present)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(FileState::Missing),
        Err(error) => Err(error.into()),
    }
}

fn load_database(path: &Path) -> Result<Value> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .context("cannot open Codex global state read-only")?;
    connection.busy_timeout(std::time::Duration::from_millis(500))?;
    let value: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE scope='global' AND key=?1",
            params![HOSTS_KEY],
            |row| row.get(0),
        )
        .optional()
        .context("cannot read Codex managed SSH host settings")?;
    value
        .map(|value| {
            serde_json::from_str::<Value>(&value)
                .context("invalid Codex SSH host settings")
                .map(|hosts| serde_json::json!({HOSTS_KEY:hosts}))
        })
        .transpose()
        .map(|value| value.unwrap_or(Value::Null))
}

fn load_legacy_state(path: &Path) -> Result<Value> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "legacy Codex global state is not a regular file"
            );
            let state = serde_json::from_slice(&fs::read(path)?)?;
            Ok(state)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(error) => Err(error.into()),
    }
}

fn managed_hosts(state: Value) -> Vec<ManagedSshHost> {
    let Some(rows) = state.get(HOSTS_KEY).and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut hosts = BTreeMap::new();
    let mut duplicates = HashSet::new();
    for row in rows {
        let Some(host_id) = row.get("hostId").and_then(Value::as_str) else {
            continue;
        };
        let Some(alias) = row.get("alias").and_then(Value::as_str) else {
            continue;
        };
        if !valid_host_id(host_id) || !valid_ssh_alias(alias) || duplicates.contains(host_id) {
            continue;
        }
        let display_name = row
            .get("displayName")
            .and_then(Value::as_str)
            .filter(|name| valid_display_name(name))
            .unwrap_or(alias);
        let host = ManagedSshHost {
            host_id: host_id.to_owned(),
            alias: alias.to_owned(),
            display_name: display_name.to_owned(),
        };
        if hosts.insert(host_id.to_owned(), host).is_some() {
            hosts.remove(host_id);
            duplicates.insert(host_id.to_owned());
        }
    }
    hosts.into_values().collect()
}

fn valid_host_id(host_id: &str) -> bool {
    !host_id.is_empty()
        && host_id.trim() == host_id
        && host_id.len() <= 256
        && !host_id.chars().any(char::is_control)
}

fn valid_ssh_alias(alias: &str) -> bool {
    !alias.is_empty()
        && !alias.starts_with('-')
        && alias.len() <= 255
        && !alias.chars().any(char::is_whitespace)
        && !alias.chars().any(char::is_control)
}

fn valid_display_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 256 && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn save_legacy(home: &Path, value: &Value) -> Result<()> {
        fs::write(
            home.join(".codex-global-state.json"),
            serde_json::to_vec(value)?,
        )?;
        Ok(())
    }

    fn create_database(home: &Path) -> Result<Connection> {
        let connection = Connection::open(home.join(".codex-global-state.sqlite"))?;
        connection.execute_batch(
            "CREATE TABLE settings(scope TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL);",
        )?;
        Ok(connection)
    }

    #[test]
    fn reads_managed_hosts_from_the_authoritative_sqlite_settings() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        save_legacy(
            home,
            &serde_json::json!({HOSTS_KEY:[{"hostId":"remote:stale","alias":"old"}]}),
        )?;
        let connection = create_database(home)?;
        connection.execute(
            "INSERT INTO settings VALUES('global', ?1, ?2)",
            params![
                HOSTS_KEY,
                serde_json::json!([
                    {"hostId":"remote:one","alias":"user@build.example","displayName":"Build"},
                    {"hostId":"remote:two","alias":"backup.example"}
                ])
                .to_string()
            ],
        )?;

        assert_eq!(
            load(home)?,
            vec![
                ManagedSshHost {
                    host_id: "remote:one".into(),
                    alias: "user@build.example".into(),
                    display_name: "Build".into(),
                },
                ManagedSshHost {
                    host_id: "remote:two".into(),
                    alias: "backup.example".into(),
                    display_name: "backup.example".into(),
                }
            ]
        );
        Ok(())
    }

    #[test]
    fn reads_legacy_json_only_when_sqlite_is_missing() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        save_legacy(
            home,
            &serde_json::json!({HOSTS_KEY:[{"hostId":"remote:one","alias":"saved"}]}),
        )?;

        assert_eq!(load(home)?[0].host_id, "remote:one");
        Ok(())
    }

    #[test]
    fn does_not_resurrect_legacy_hosts_when_sqlite_exists_but_is_invalid() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        save_legacy(
            home,
            &serde_json::json!({HOSTS_KEY:[{"hostId":"remote:stale","alias":"old"}]}),
        )?;
        fs::write(home.join(".codex-global-state.sqlite"), b"not sqlite")?;

        assert!(load(home).is_err());
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_ids_and_invalid_aliases_without_exposing_them() -> Result<()> {
        let state = serde_json::json!({
            HOSTS_KEY:[
                {"hostId":"remote:duplicate","alias":"first"},
                {"hostId":"remote:duplicate","alias":"second"},
                {"hostId":"remote:bad-option","alias":"-oProxyCommand=bad"},
                {"hostId":"remote:spaces","alias":"build server"},
                {"hostId":"remote:newline","alias":"build\nserver"},
                {"hostId":"remote:kept","alias":"alice@build.example","displayName":""}
            ]
        });

        let hosts = managed_hosts(state);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].host_id, "remote:kept");
        assert_eq!(hosts[0].alias, "alice@build.example");
        assert_eq!(hosts[0].display_name, "alice@build.example");
        Ok(())
    }

    #[test]
    fn refuses_non_absolute_codex_home() {
        assert!(load(Path::new("relative")).is_err());
    }
}
