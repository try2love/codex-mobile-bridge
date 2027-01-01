//! Shared single-row login transaction. The platform vault owns key material.
pub use crate::zcode_login_model::{ZcodeLoginSecret, ZcodeLoginStatus};
use crate::{
    credential_vault::{FileImage, ObjectIdentity, Root, Vault, object, read_bytes},
    zcode_login_model::{decode_login, encode_login},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::NamedTempFile;
use uuid::Uuid;

const FILE: &str = "zcode-official-auth.sqlite3";
const PURPOSE: &str = "zcode-official";
const APPLICATION: i64 = 0x434d5a31;
const MAX_DATABASE: u64 = 4 * 1024 * 1024;
const MAX_CIPHER: usize = 64 * 1024 + 32;
const CREATE: &str = "CREATE TABLE login (id INTEGER PRIMARY KEY CHECK(id=1), revision TEXT NOT NULL, payload BLOB NOT NULL)";

pub fn zcode_login_path(profile: &Path) -> PathBuf {
    profile.join(FILE)
}

#[derive(Clone, Eq, PartialEq)]
struct RowImage {
    revision: Uuid,
    digest: [u8; 32],
}

struct Record {
    revision: Uuid,
    encrypted: Vec<u8>,
}

impl Record {
    fn image(&self) -> RowImage {
        RowImage {
            revision: self.revision,
            digest: Sha256::digest(&self.encrypted).into(),
        }
    }
}

#[derive(Clone)]
enum Target {
    File(Option<FileImage>),
    Login {
        database: Option<ObjectIdentity>,
        row: Option<RowImage>,
        vault: Vault,
    },
}

#[derive(Clone)]
pub struct ZcodeLoginWriteGuard {
    path: PathBuf,
    root: Root,
    target: Target,
    _database: Option<Arc<File>>,
}

impl ZcodeLoginWriteGuard {
    pub fn capture(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), "ZCode 登录资料路径必须是绝对路径");
        let root = Root::capture(path.parent().context("ZCode 登录资料目录缺失")?, false)?;
        let name = name(path)?;
        if name == FILE {
            let (handle, record) = read_record(&root)?;
            let database = handle.as_ref().map(object).transpose()?;
            let vault = Vault::capture(&root)?;
            Ok(Self {
                path: path.to_owned(),
                root,
                target: Target::Login {
                    database,
                    row: record.map(|r| r.image()),
                    vault,
                },
                _database: handle.map(Arc::new),
            })
        } else {
            let image = read_bytes(&root, name, 1024 * 1024)?.map(|value| value.image);
            Ok(Self {
                path: path.to_owned(),
                root,
                target: Target::File(image),
                _database: None,
            })
        }
    }

    pub fn verify_current(&self, path: &Path) -> Result<()> {
        ensure!(path == self.path, "ZCode 登录资料目标与核验记录不匹配");
        self.root.verify()?;
        match &self.target {
            Target::File(expected) => {
                let actual =
                    read_bytes(&self.root, name(path)?, 1024 * 1024)?.map(|value| value.image);
                ensure!(&actual == expected, "ZCode 链接资料已经变化");
            }
            Target::Login {
                database,
                row,
                vault,
            } => {
                verify_record(&self.root, *database, row.as_ref())?;
                vault.verify()?;
                #[cfg(target_os = "linux")]
                if row.is_some() {
                    vault.verify_keyring()?;
                    verify_record(&self.root, *database, row.as_ref())?;
                }
            }
        }
        Ok(())
    }
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|value| value.to_str())
        .context("ZCode 登录资料文件名无效")
}

fn check_schema(connection: &Connection) -> Result<()> {
    let application: i64 = connection.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let mode: String = connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    ensure!(
        application == APPLICATION && version == 1 && mode == "delete",
        "ZCode 登录数据库格式无法确认"
    );
    let sql: String = connection.query_row(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='login'",
        [],
        |row| row.get(0),
    )?;
    let objects: i64 = connection.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        sql == CREATE && objects == 1,
        "ZCode 登录数据库结构无法确认"
    );
    Ok(())
}

fn connect(path: &Path, write: bool) -> Result<Connection> {
    let mode = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let connection = Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    connection.busy_timeout(Duration::from_millis(250))?;
    connection.execute_batch("PRAGMA trusted_schema=OFF")?;
    check_schema(&connection)?;
    if write {
        connection.execute_batch("PRAGMA secure_delete=ON; PRAGMA synchronous=FULL")?;
    }
    Ok(connection)
}

fn row(connection: &Connection) -> Result<Option<Record>> {
    let unexpected: i64 =
        connection.query_row("SELECT count(*) FROM login WHERE id<>1", [], |row| {
            row.get(0)
        })?;
    ensure!(unexpected == 0, "ZCode 登录数据库包含未知记录");
    let value: Option<(String, Vec<u8>)> = connection
        .query_row("SELECT revision,payload FROM login WHERE id=1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    value
        .map(|(revision, encrypted)| {
            let parsed = Uuid::parse_str(&revision)?;
            ensure!(
                !parsed.is_nil() && parsed.to_string() == revision && encrypted.len() <= MAX_CIPHER,
                "ZCode 登录记录无效"
            );
            Ok(Record {
                revision: parsed,
                encrypted,
            })
        })
        .transpose()
}

fn read_record(root: &Root) -> Result<(Option<File>, Option<Record>)> {
    let Some(file) = root.open(FILE, MAX_DATABASE)? else {
        return Ok((None, None));
    };
    let identity = object(&file)?;
    let connection = connect(&root.path.join(FILE), false)?;
    let record = row(&connection)?;
    root.same_object(FILE, identity, MAX_DATABASE)?;
    Ok((Some(file), record))
}

fn verify_record(
    root: &Root,
    expected: Option<ObjectIdentity>,
    image: Option<&RowImage>,
) -> Result<()> {
    let (file, current) = read_record(root)?;
    ensure!(
        file.as_ref().map(object).transpose()? == expected
            && current.as_ref().map(Record::image).as_ref() == image,
        "ZCode 登录资料已被其他操作修改"
    );
    Ok(())
}

pub fn save_zcode_login(path: &Path, jwt: &str, provider: &str, display_name: &str) -> Result<()> {
    let guard = ZcodeLoginWriteGuard::capture(path)?;
    save_zcode_login_guarded(path, &guard, jwt, provider, display_name)
}

pub fn save_zcode_login_guarded(
    path: &Path,
    guard: &ZcodeLoginWriteGuard,
    jwt: &str,
    provider: &str,
    display_name: &str,
) -> Result<()> {
    let plaintext = encode_login(jwt, provider, display_name)?;
    guard.verify_current(path)?;
    let Target::Login {
        database,
        row: expected,
        vault,
    } = &guard.target
    else {
        anyhow::bail!("ZCode 登录写入不能使用链接快照")
    };
    let (encrypted, bound) = vault.seal(PURPOSE, &plaintext, expected.is_none())?;
    verify_record(&guard.root, *database, expected.as_ref())?;
    let revision = Uuid::new_v4().to_string();
    if let Some(database) = database {
        let mut connection = connect(path, true)?;
        guard.root.same_object(FILE, *database, MAX_DATABASE)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            row(&transaction)?.as_ref().map(Record::image).as_ref() == expected.as_ref(),
            "ZCode 登录资料已被其他操作修改"
        );
        bound.verify()?;
        transaction.execute("INSERT INTO login(id,revision,payload) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,payload=excluded.payload", params![revision, encrypted])?;
        guard.root.same_object(FILE, *database, MAX_DATABASE)?;
        bound.verify()?;
        transaction.commit()?;
        guard.root.same_object(FILE, *database, MAX_DATABASE)?;
    } else {
        let temporary = NamedTempFile::new_in(&guard.root.path)?;
        let identity = object(temporary.as_file())?;
        let mut connection = Connection::open_with_flags(
            temporary.path(),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.execute_batch(&format!("PRAGMA application_id={APPLICATION}; PRAGMA user_version=1; PRAGMA secure_delete=ON; PRAGMA synchronous=FULL; {CREATE};"))?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO login(id,revision,payload) VALUES(1,?1,?2)",
            params![revision, encrypted],
        )?;
        transaction.commit()?;
        connection.close().map_err(|(_, error)| error)?;
        temporary.as_file().sync_all()?;
        verify_record(&guard.root, None, None)?;
        bound.verify()?;
        let published = temporary
            .persist_noclobber(path)
            .map_err(|error| error.error)?;
        guard.root.same_object(FILE, identity, MAX_DATABASE)?;
        drop(published);
        guard.root.sync()?;
    }
    guard.root.verify()?;
    bound.verify()?;
    Ok(())
}

pub fn clear_zcode_login_guarded(path: &Path, guard: &ZcodeLoginWriteGuard) -> Result<bool> {
    guard.verify_current(path)?;
    let Target::Login {
        database,
        row: expected,
        vault,
    } = &guard.target
    else {
        anyhow::bail!("ZCode 登录清除不能使用链接快照")
    };
    let Some(expected) = expected else {
        return Ok(false);
    };
    let database = database.context("ZCode 登录数据库缺失")?;
    let mut connection = connect(path, true)?;
    guard.root.same_object(FILE, database, MAX_DATABASE)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(
        row(&transaction)?.as_ref().map(Record::image).as_ref() == Some(expected),
        "ZCode 登录资料已被其他操作修改"
    );
    vault.verify()?;
    ensure!(
        transaction.execute("DELETE FROM login WHERE id=1", [])? == 1,
        "ZCode 登录记录已变化"
    );
    guard.root.same_object(FILE, database, MAX_DATABASE)?;
    vault.verify()?;
    transaction.commit()?;
    guard.root.same_object(FILE, database, MAX_DATABASE)?;
    vault.verify()?;
    Ok(true)
}

fn load(path: &Path) -> Result<Option<ZcodeLoginSecret>> {
    ensure!(name(path)? == FILE, "ZCode 登录资料文件名无效");
    let guard = ZcodeLoginWriteGuard::capture(path)?;
    let Target::Login {
        database,
        row: expected,
        vault,
    } = &guard.target
    else {
        unreachable!()
    };
    let (_, record) = read_record(&guard.root)?;
    let Some(record) = record else {
        guard.verify_current(path)?;
        return Ok(None);
    };
    ensure!(
        Some(record.image()).as_ref() == expected.as_ref(),
        "ZCode 登录资料已变化"
    );
    let plaintext = vault.open(PURPOSE, &record.encrypted)?;
    let secret = decode_login(&plaintext)?;
    // open() has already verified the key. Recheck the database after the read.
    verify_record(&guard.root, *database, expected.as_ref())?;
    vault.verify()?;
    Ok(Some(secret))
}

pub fn read_zcode_login_status(path: &Path) -> Result<ZcodeLoginStatus> {
    Ok(load(path)?.map_or(
        ZcodeLoginStatus {
            configured: false,
            provider: None,
            name: None,
        },
        |secret| secret.status(),
    ))
}

pub fn with_zcode_login<T>(
    path: &Path,
    callback: impl FnOnce(&ZcodeLoginSecret) -> T,
) -> Result<T> {
    let secret = load(path)?.context("尚未保存 ZCode 官方登录")?;
    Ok(callback(&secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = zcode_login_path(directory.path());
        (directory, path)
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn status_is_passive_and_round_trip_does_not_project_secrets() -> Result<()> {
        let (directory, path) = fixture();
        assert!(!read_zcode_login_status(&path)?.configured);
        assert_eq!(fs::read_dir(directory.path())?.count(), 0);
        save_zcode_login(&path, "synthetic.jwt", "zai", "Synthetic")?;
        let status = read_zcode_login_status(&path)?;
        assert!(status.configured);
        assert!(!serde_json::to_string(&status)?.contains("synthetic.jwt"));
        assert!(!format!("{status:?}").contains("synthetic.jwt"));
        assert!(!fs::read(&path)?.windows(13).any(|v| v == b"synthetic.jwt"));
        let identity = with_zcode_login(&path, |s| {
            (
                s.with_jwt(str::to_owned),
                s.provider().to_owned(),
                s.name().to_owned(),
            )
        })?;
        assert_eq!(
            identity,
            ("synthetic.jwt".into(), "zai".into(), "Synthetic".into())
        );
        let key_path = directory
            .path()
            .join(".credential-vault")
            .join(crate::credential_vault::KEY_FILE);
        let key = fs::read(&key_path)?;
        save_zcode_login(&path, "new.jwt", "bigmodel", "Next")?;
        assert_eq!(fs::read(key_path)?, key);
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn stale_save_and_clear_preserve_a_newer_login() -> Result<()> {
        let (_directory, path) = fixture();
        let absent = ZcodeLoginWriteGuard::capture(&path)?;
        save_zcode_login(&path, "first.jwt", "zai", "First")?;
        assert!(clear_zcode_login_guarded(&path, &absent).is_err());
        let old = ZcodeLoginWriteGuard::capture(&path)?;
        save_zcode_login(&path, "second.jwt", "zai_cn", "Second")?;
        assert!(save_zcode_login_guarded(&path, &old, "late.jwt", "zai", "Late").is_err());
        assert!(clear_zcode_login_guarded(&path, &old).is_err());
        assert_eq!(
            with_zcode_login(&path, |s| s.with_jwt(str::to_owned))?,
            "second.jwt"
        );
        let current = ZcodeLoginWriteGuard::capture(&path)?;
        assert!(clear_zcode_login_guarded(&path, &current)?);
        assert!(path.exists());
        assert!(!read_zcode_login_status(&path)?.configured);
        assert!(!clear_zcode_login_guarded(
            &path,
            &ZcodeLoginWriteGuard::capture(&path)?
        )?);
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn missing_or_replaced_key_never_regenerates_over_existing_ciphertext() -> Result<()> {
        let (directory, path) = fixture();
        save_zcode_login(&path, "first.jwt", "zai", "First")?;
        let guard = ZcodeLoginWriteGuard::capture(&path)?;
        let key = directory
            .path()
            .join(".credential-vault")
            .join(crate::credential_vault::KEY_FILE);
        let before = fs::read(&path)?;
        let original = fs::read(&key)?;
        fs::write(&key, [3_u8; 32])?;
        assert!(guard.verify_current(&path).is_err());
        assert!(read_zcode_login_status(&path).is_err());
        fs::remove_file(&key)?;
        assert!(save_zcode_login(&path, "later.jwt", "zai", "Later").is_err());
        assert!(!key.exists());
        assert_eq!(fs::read(&path)?, before);
        fs::write(&key, original)?;
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
        assert!(read_zcode_login_status(&path)?.configured);
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn database_key_links_permissions_and_parent_replacement_are_rejected() -> Result<()> {
        let (directory, path) = fixture();
        save_zcode_login(&path, "first.jwt", "zai", "First")?;
        let outside = directory.path().join("outside");
        fs::rename(&path, &outside)?;
        symlink(&outside, &path)?;
        assert!(read_zcode_login_status(&path).is_err());
        fs::remove_file(&path)?;
        fs::hard_link(&outside, &path)?;
        assert!(read_zcode_login_status(&path).is_err());
        fs::remove_file(&path)?;
        fs::rename(&outside, &path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(read_zcode_login_status(&path).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let guard = ZcodeLoginWriteGuard::capture(&path)?;
        let moved = directory.path().with_extension("moved");
        fs::rename(directory.path(), &moved)?;
        fs::create_dir(directory.path())?;
        assert!(guard.verify_current(&path).is_err());
        fs::remove_dir(directory.path())?;
        fs::rename(&moved, directory.path())?;
        Ok(())
    }

    #[test]
    fn link_snapshots_stay_read_only_and_cannot_clear_login_rows() -> Result<()> {
        let (directory, _path) = fixture();
        let link = directory.path().join("zcode-official.json");
        fs::write(&link, br#"{"link":"https://zcode.z.ai/remote/v4"}"#)?;
        fs::set_permissions(&link, fs::Permissions::from_mode(0o600))?;
        let guard = ZcodeLoginWriteGuard::capture(&link)?;
        guard.verify_current(&link)?;
        assert!(clear_zcode_login_guarded(&link, &guard).is_err());
        fs::write(&link, b"changed")?;
        assert!(guard.verify_current(&link).is_err());
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn guarded_clear_zeros_the_old_ciphertext_without_deleting_the_database() -> Result<()> {
        let (_directory, path) = fixture();
        save_zcode_login(&path, "synthetic.jwt", "zai", "Synthetic")?;
        let encrypted = row(&connect(&path, false)?)?.unwrap().encrypted;
        assert!(
            std::fs::read(&path)?
                .windows(encrypted.len())
                .any(|value| value == encrypted)
        );
        let guard = ZcodeLoginWriteGuard::capture(&path)?;
        assert!(clear_zcode_login_guarded(&path, &guard)?);
        assert!(path.exists());
        assert!(
            !std::fs::read(&path)?
                .windows(encrypted.len())
                .any(|value| value == encrypted)
        );
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn two_stale_first_writers_cannot_replace_the_winning_key_or_login() -> Result<()> {
        let (_directory, path) = fixture();
        let first = ZcodeLoginWriteGuard::capture(&path)?;
        let second = ZcodeLoginWriteGuard::capture(&path)?;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let workers: Vec<_> = [first, second]
            .into_iter()
            .enumerate()
            .map(|(index, guard)| {
                let barrier = barrier.clone();
                let path = path.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    save_zcode_login_guarded(
                        &path,
                        &guard,
                        &format!("writer-{index}.jwt"),
                        "zai",
                        "Fixture",
                    )
                    .is_ok()
                })
            })
            .collect();
        assert_eq!(
            workers
                .into_iter()
                .map(|worker| usize::from(worker.join().unwrap()))
                .sum::<usize>(),
            1
        );
        assert!(read_zcode_login_status(&path)?.configured);
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn malformed_or_extra_database_records_are_not_reinitialized() -> Result<()> {
        let (_directory, path) = fixture();
        save_zcode_login(&path, "synthetic.jwt", "zai", "Fixture")?;
        let connection = Connection::open(&path)?;
        connection.execute_batch("PRAGMA ignore_check_constraints=ON; INSERT INTO login(id,revision,payload) SELECT 2,revision,payload FROM login WHERE id=1")?;
        drop(connection);
        let before = std::fs::read(&path)?;
        assert!(read_zcode_login_status(&path).is_err());
        assert!(save_zcode_login(&path, "replacement.jwt", "zai", "Replacement").is_err());
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }
}
