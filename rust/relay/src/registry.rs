//! SQLite metadata only; never stores model keys, chat bodies or raw tokens.

use crate::stream::{RelayError, RelayResult};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

pub const PHONE_LIFETIME: i64 = 180 * 86400;

pub fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub fn token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hex_id_16() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn digest(value: &str) -> RelayResult<String> {
    if value.len() > 256 {
        return Err(RelayError::value("Invalid token"));
    }
    Ok(hex::encode(Sha256::digest(value.as_bytes())))
}

pub fn label(value: &str) -> RelayResult<String> {
    if value.trim().is_empty()
        || value.chars().count() > 80
        || value.chars().any(|ch| (ch as u32) < 32)
    {
        return Err(RelayError::value("Name must contain 1–80 characters"));
    }
    Ok(value.trim().to_owned())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InvitationGrant {
    pub id: String,
    pub invitation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InvitationRecord {
    pub id: String,
    pub owner: String,
    pub expires: f64,
    pub used: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredDevice {
    pub device_id: String,
    pub device_token: String,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeviceRow {
    pub id: String,
    pub hash: String,
    pub owner: String,
    pub name: String,
    pub created: f64,
    pub revoked: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeviceSummary {
    pub id: String,
    pub owner: String,
    pub name: String,
    pub created: f64,
    pub revoked: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairGrant {
    pub id: String,
    pub token: String,
    pub expires: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PendingPair {
    pub id: String,
    pub name: String,
    pub expires: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhoneRow {
    pub id: String,
    pub hash: String,
    pub device: String,
    pub name: String,
    pub csrf: String,
    pub expires: f64,
    pub revoked: i64,
    pub computer_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhoneSummary {
    pub id: String,
    pub name: String,
    pub expires: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdminSession {
    pub csrf: String,
    pub expires: f64,
}

pub struct Registry {
    db: Mutex<Connection>,
    path: PathBuf,
}

impl Registry {
    pub fn open(directory: impl AsRef<Path>) -> RelayResult<Self> {
        let directory = directory.as_ref();
        fs::create_dir_all(directory)
            .map_err(|err| RelayError::value(format!("Unable to create relay data dir: {err}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }
        let path = directory.join("relay.sqlite3");
        let db = Connection::open(&path)
            .map_err(|err| RelayError::value(format!("Unable to open relay database: {err}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
        db.busy_timeout(Duration::from_secs(10))
            .map_err(|err| RelayError::value(format!("SQLite busy timeout failed: {err}")))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS invitations (id TEXT PRIMARY KEY, hash TEXT UNIQUE,
                owner TEXT, expires REAL, used INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS devices (id TEXT PRIMARY KEY, hash TEXT UNIQUE,
                owner TEXT, name TEXT, created REAL, revoked INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS pairs (id TEXT PRIMARY KEY, hash TEXT UNIQUE,
                device TEXT, expires REAL, claim TEXT UNIQUE, name TEXT, state TEXT);
            CREATE TABLE IF NOT EXISTS phones (id TEXT PRIMARY KEY, hash TEXT UNIQUE,
                device TEXT, name TEXT, csrf TEXT, expires REAL, revoked INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS admin_credentials (id INTEGER PRIMARY KEY CHECK(id=1), hash TEXT);
            CREATE TABLE IF NOT EXISTS admin_sessions (hash TEXT PRIMARY KEY, csrf TEXT, expires REAL);",
        )
        .map_err(|err| RelayError::value(format!("SQLite schema init failed: {err}")))?;

        Ok(Self {
            db: Mutex::new(db),
            path,
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.path
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn invite(&self, owner: &str, hours: i64) -> RelayResult<InvitationGrant> {
        if !(1..=720).contains(&hours) {
            return Err(RelayError::value("Invitation lifetime must be 1–720 hours"));
        }
        let owner = label(owner)?;
        let secret = token();
        let identifier = hex_id_16();
        let hash = digest(&secret)?;
        let expires = now_seconds() + (hours as f64) * 3600.0;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO invitations VALUES(?1,?2,?3,?4,0)",
            params![identifier, hash, owner, expires],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(InvitationGrant {
            id: identifier,
            invitation: secret,
        })
    }

    pub fn invitations(&self) -> RelayResult<Vec<InvitationRecord>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT id,owner,expires,used FROM invitations ORDER BY expires DESC")
            .map_err(|err| RelayError::value(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(InvitationRecord {
                    id: row.get(0)?,
                    owner: row.get(1)?,
                    expires: row.get(2)?,
                    used: row.get(3)?,
                })
            })
            .map_err(|err| RelayError::value(err.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|err| RelayError::value(err.to_string()))
    }

    pub fn rotate_admin_token(&self) -> RelayResult<String> {
        let secret = token();
        let hash = digest(&secret)?;
        let mut conn = self.conn();
        let tx = conn
            .transaction()
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "INSERT OR REPLACE INTO admin_credentials VALUES(1,?1)",
            params![hash],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute("DELETE FROM admin_sessions", [])
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(secret)
    }

    pub fn admin_configured(&self) -> RelayResult<bool> {
        let conn = self.conn();
        let exists = conn
            .query_row("SELECT 1 FROM admin_credentials WHERE id=1", [], |_| Ok(()))
            .optional()
            .map_err(|err| RelayError::value(err.to_string()))?
            .is_some();
        Ok(exists)
    }

    pub fn admin_login(&self, key: &str) -> RelayResult<(String, String)> {
        let key_hash = digest(key)?;
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| RelayError::value(err.to_string()))?;
        let stored: Option<String> = tx
            .query_row("SELECT hash FROM admin_credentials WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|err| RelayError::value(err.to_string()))?;
        let matched = stored
            .as_deref()
            .is_some_and(|expected| expected.as_bytes().ct_eq(key_hash.as_bytes()).into());
        if !matched {
            return Err(RelayError::permission("管理密钥无效或尚未设置"));
        }
        let now = now_seconds();
        let secret = token();
        let csrf = token();
        let expires = now + 8.0 * 3600.0;
        let session_hash = digest(&secret)?;
        tx.execute("DELETE FROM admin_sessions WHERE expires<=?1", params![now])
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "INSERT INTO admin_sessions VALUES(?1,?2,?3)",
            params![session_hash, csrf, expires],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok((secret, csrf))
    }

    pub fn admin_session(&self, secret: &str) -> RelayResult<AdminSession> {
        let hash = digest(secret)?;
        let conn = self.conn();
        conn.query_row(
            "SELECT csrf,expires FROM admin_sessions WHERE hash=?1 AND expires>?2",
            params![hash, now_seconds()],
            |row| {
                Ok(AdminSession {
                    csrf: row.get(0)?,
                    expires: row.get(1)?,
                })
            },
        )
        .optional()
        .map_err(|err| RelayError::value(err.to_string()))?
        .ok_or_else(|| RelayError::permission("管理登录已失效，请重新登录"))
    }

    pub fn admin_logout(&self, secret: &str) -> RelayResult<()> {
        let hash = digest(secret)?;
        let conn = self.conn();
        conn.execute("DELETE FROM admin_sessions WHERE hash=?1", params![hash])
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(())
    }

    pub fn register(&self, invitation: &str, name: &str) -> RelayResult<RegisteredDevice> {
        let name = label(name)?;
        let inv_hash = digest(invitation)?;
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| RelayError::value(err.to_string()))?;
        let now = now_seconds();
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT id,owner FROM invitations WHERE hash=?1 AND used=0 AND expires>?2",
                params![inv_hash, now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|err| RelayError::value(err.to_string()))?;
        let Some((inv_id, owner)) = row else {
            return Err(RelayError::permission("Invitation expired or already used"));
        };
        let identifier = hex_id_16();
        let secret = token();
        let dev_hash = digest(&secret)?;
        tx.execute("UPDATE invitations SET used=1 WHERE id=?1", params![inv_id])
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "INSERT INTO devices VALUES(?1,?2,?3,?4,?5,0)",
            params![identifier, dev_hash, owner, name, now_seconds()],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(RegisteredDevice {
            device_id: identifier,
            device_token: secret,
            device_name: name,
        })
    }

    pub fn device(&self, secret: &str) -> RelayResult<DeviceRow> {
        let hash = digest(secret)?;
        let conn = self.conn();
        conn.query_row(
            "SELECT id,hash,owner,name,created,revoked FROM devices WHERE hash=?1 AND revoked=0",
            params![hash],
            |row| {
                Ok(DeviceRow {
                    id: row.get(0)?,
                    hash: row.get(1)?,
                    owner: row.get(2)?,
                    name: row.get(3)?,
                    created: row.get(4)?,
                    revoked: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|err| RelayError::value(err.to_string()))?
        .ok_or_else(|| RelayError::permission("Device authorization revoked or invalid"))
    }

    pub fn active(&self, identifier: &str) -> bool {
        let conn = self.conn();
        Self::active_on_conn(&conn, identifier)
    }

    fn active_on_conn(conn: &Connection, identifier: &str) -> bool {
        conn.query_row(
            "SELECT 1 FROM devices WHERE id=?1 AND revoked=0",
            params![identifier],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
    }

    pub fn devices(&self) -> RelayResult<Vec<DeviceSummary>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT id,owner,name,created,revoked FROM devices ORDER BY created")
            .map_err(|err| RelayError::value(err.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(DeviceSummary {
                    id: row.get(0)?,
                    owner: row.get(1)?,
                    name: row.get(2)?,
                    created: row.get(3)?,
                    revoked: row.get(4)?,
                })
            })
            .map_err(|err| RelayError::value(err.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|err| RelayError::value(err.to_string()))
    }

    pub fn revoke(&self, identifier: &str) -> RelayResult<()> {
        let mut conn = self.conn();
        let tx = conn
            .transaction()
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "UPDATE devices SET revoked=1 WHERE id=?1",
            params![identifier],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "UPDATE phones SET revoked=1 WHERE device=?1",
            params![identifier],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute("DELETE FROM pairs WHERE device=?1", params![identifier])
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(())
    }

    pub fn pair(&self, device: &str) -> RelayResult<PairGrant> {
        let secret = token();
        let identifier = hex_id_16();
        let now = now_seconds();
        let expires = now + 300.0;
        let hash = digest(&secret)?;
        let mut conn = self.conn();
        let tx = conn
            .transaction()
            .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "DELETE FROM pairs WHERE device=?1 OR expires<?2",
            params![device, now],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "INSERT INTO pairs VALUES(?1,?2,?3,?4,NULL,NULL,'waiting')",
            params![identifier, hash, device, expires],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(PairGrant {
            id: identifier,
            token: secret,
            expires,
        })
    }

    pub fn claim(&self, secret: &str, name: &str) -> RelayResult<String> {
        let name = label(name)?;
        let hash = digest(secret)?;
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| RelayError::value(err.to_string()))?;
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT id,device FROM pairs WHERE hash=?1 AND state='waiting' AND expires>?2",
                params![hash, now_seconds()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|err| RelayError::value(err.to_string()))?;
        let Some((pair_id, device_id)) = row else {
            return Err(RelayError::permission("Pairing expired or already claimed"));
        };
        if !Self::active_on_conn(&tx, &device_id) {
            return Err(RelayError::permission("Pairing expired or already claimed"));
        }
        let claim = token();
        let claim_hash = digest(&claim)?;
        tx.execute(
            "UPDATE pairs SET claim=?1,name=?2,state='pending' WHERE id=?3",
            params![claim_hash, name, pair_id],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(claim)
    }

    pub fn pending(&self, device: &str) -> RelayResult<Vec<PendingPair>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT id,name,expires FROM pairs WHERE device=?1 AND state='pending' AND expires>?2",
            )
            .map_err(|err| RelayError::value(err.to_string()))?;
        let rows = stmt
            .query_map(params![device, now_seconds()], |row| {
                Ok(PendingPair {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    expires: row.get(2)?,
                })
            })
            .map_err(|err| RelayError::value(err.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|err| RelayError::value(err.to_string()))
    }

    pub fn approve(&self, device: &str, identifier: &str, approved: bool) -> RelayResult<()> {
        let next_state = if approved { "approved" } else { "denied" };
        let conn = self.conn();
        let updated = conn
            .execute(
                "UPDATE pairs SET state=?1 WHERE device=?2 AND id=?3 AND state='pending' AND expires>?4",
                params![next_state, device, identifier, now_seconds()],
            )
            .map_err(|err| RelayError::value(err.to_string()))?;
        if updated != 1 {
            return Err(RelayError::permission(
                "Pairing expired or belongs to another device",
            ));
        }
        Ok(())
    }

    pub fn consume(
        &self,
        claim: &str,
        device: Option<&str>,
    ) -> RelayResult<(Value, Option<String>)> {
        let claim_hash = digest(claim)?;
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| RelayError::value(err.to_string()))?;
        let now = now_seconds();
        let row: Option<(String, String, Option<String>, String)> = tx
            .query_row(
                "SELECT id,device,name,state FROM pairs WHERE claim=?1 AND expires>?2",
                params![claim_hash, now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|err| RelayError::value(err.to_string()))?;
        let Some((pair_id, pair_device, pair_name, state)) = row else {
            return Err(RelayError::permission("Pairing expired"));
        };
        if !Self::active_on_conn(&tx, &pair_device)
            || device.is_some_and(|expected| expected != pair_device)
        {
            return Err(RelayError::permission("Pairing expired"));
        }
        if state != "approved" {
            return Ok((json!({ "state": state }), None));
        }
        let count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM phones WHERE device=?1 AND revoked=0 AND expires>?2",
                params![pair_device, now],
                |r| r.get(0),
            )
            .map_err(|err| RelayError::value(err.to_string()))?;
        if count >= 16 {
            return Err(RelayError::value(
                "Revoke a phone before adding more (limit 16)",
            ));
        }
        let secret = token();
        let identifier = hex_id_16();
        let csrf = token();
        let phone_hash = digest(&secret)?;
        let phone_name = pair_name.unwrap_or_default();
        let expires = now + (PHONE_LIFETIME as f64);
        tx.execute(
            "INSERT INTO phones VALUES(?1,?2,?3,?4,?5,?6,0)",
            params![
                identifier,
                phone_hash,
                pair_device,
                phone_name,
                csrf,
                expires
            ],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.execute(
            "UPDATE pairs SET state='used' WHERE id=?1",
            params![pair_id],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        tx.commit()
            .map_err(|err| RelayError::value(err.to_string()))?;
        Ok((
            json!({
                "state": "approved",
                "csrf": csrf,
                "deviceId": pair_device,
            }),
            Some(secret),
        ))
    }

    pub fn phone(&self, secret: &str) -> RelayResult<PhoneRow> {
        let hash = digest(secret)?;
        let conn = self.conn();
        let row = conn
            .query_row(
                "SELECT p.id,p.hash,p.device,p.name,p.csrf,p.expires,p.revoked,d.name AS computer_name
                 FROM phones p JOIN devices d ON p.device=d.id
                 WHERE p.hash=?1 AND p.revoked=0 AND d.revoked=0 AND p.expires>?2",
                params![hash, now_seconds()],
                |r| {
                    Ok(PhoneRow {
                        id: r.get(0)?,
                        hash: r.get(1)?,
                        device: r.get(2)?,
                        name: r.get(3)?,
                        csrf: r.get(4)?,
                        expires: r.get(5)?,
                        revoked: r.get(6)?,
                        computer_name: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(|err| RelayError::value(err.to_string()))?;
        let Some(row) = row else {
            return Err(RelayError::permission(
                "Phone authorization expired or revoked",
            ));
        };
        if !Self::active_on_conn(&conn, &row.device) {
            return Err(RelayError::permission(
                "Phone authorization expired or revoked",
            ));
        }
        Ok(row)
    }

    pub fn phones(&self, device: &str) -> RelayResult<Vec<PhoneSummary>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT id,name,expires FROM phones WHERE device=?1 AND revoked=0 AND expires>?2",
            )
            .map_err(|err| RelayError::value(err.to_string()))?;
        let rows = stmt
            .query_map(params![device, now_seconds()], |row| {
                Ok(PhoneSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    expires: row.get(2)?,
                })
            })
            .map_err(|err| RelayError::value(err.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|err| RelayError::value(err.to_string()))
    }

    pub fn renew_phone(&self, phone: &PhoneRow) -> RelayResult<bool> {
        let now = now_seconds();
        if phone.expires < now + (PHONE_LIFETIME as f64) - 86400.0 {
            let conn = self.conn();
            conn.execute(
                "UPDATE phones SET expires=?1 WHERE id=?2 AND revoked=0 AND expires>?3",
                params![now + (PHONE_LIFETIME as f64), phone.id, now],
            )
            .map_err(|err| RelayError::value(err.to_string()))?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn revoke_phone(&self, device: &str, identifier: &str) -> RelayResult<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE phones SET revoked=1 WHERE device=?1 AND id=?2",
            params![device, identifier],
        )
        .map_err(|err| RelayError::value(err.to_string()))?;
        Ok(())
    }

    #[cfg(test)]
    pub fn execute_raw(&self, sql: &str) -> RelayResult<()> {
        let conn = self.conn();
        conn.execute_batch(sql)
            .map_err(|err| RelayError::value(err.to_string()))
    }
}
