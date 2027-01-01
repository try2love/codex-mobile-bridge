use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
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
    let root = match home.canonicalize() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result?,
    };
    let Some(value) = super::global_state::read_setting(&root, HOSTS_KEY)? else {
        return Ok(Vec::new());
    };
    Ok(managed_hosts(
        value
            .as_array()
            .context("invalid Codex SSH host settings")?,
    ))
}

fn managed_hosts(rows: &[Value]) -> Vec<ManagedSshHost> {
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
    use rusqlite::{Connection, params};
    use std::fs;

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
    fn json_cannot_register_hosts_when_sqlite_or_its_global_row_is_missing() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        save_legacy(
            home,
            &serde_json::json!({HOSTS_KEY:[{"hostId":"remote:one","alias":"saved"}]}),
        )?;

        assert!(load(home)?.is_empty());
        assert!(!home.join(".codex-global-state.sqlite").exists());
        let db = create_database(home)?;
        db.execute(
            "INSERT INTO settings VALUES('other', ?1, '[]')",
            [HOSTS_KEY],
        )?;
        assert!(load(home)?.is_empty());
        db.execute(
            "INSERT INTO settings VALUES('global', ?1, '{}')",
            [HOSTS_KEY],
        )?;
        assert!(load(home).is_err());
        db.execute("UPDATE settings SET value='[]' WHERE scope='global'", [])?;
        db.execute(
            "INSERT INTO settings VALUES('global', ?1, '[]')",
            [HOSTS_KEY],
        )?;
        assert!(load(home).is_err());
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
        let rows = serde_json::json!([
                {"hostId":"remote:duplicate","alias":"first"},
                {"hostId":"remote:duplicate","alias":"second"},
                {"hostId":"remote:bad-option","alias":"-oProxyCommand=bad"},
                {"hostId":"remote:spaces","alias":"build server"},
                {"hostId":"remote:newline","alias":"build\nserver"},
                {"hostId":"remote:kept","alias":"alice@build.example","displayName":""}
        ]);

        let hosts = managed_hosts(rows.as_array().unwrap());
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
