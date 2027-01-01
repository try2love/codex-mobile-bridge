use anyhow::{Result, ensure};
use bridge_domain::{CodexOwnerIdentity, Delivery};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{fs, fs::OpenOptions, path::Path};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

pub struct WriteReceipts {
    path: std::path::PathBuf,
}

pub enum Reservation {
    Reserved,
    Previous(Delivery),
}

pub enum CreationReservation {
    Reserved,
    Recorded { thread: Uuid, complete: bool },
}

impl WriteReceipts {
    // A profile check must never initialize a history or receipt database.
    // The existing receipts identify owners by digest, so an unresolved write
    // cannot be proven to belong to another Codex home of this Linux user.
    #[cfg(target_os = "linux")]
    pub fn has_unknown(cache: &Path) -> Result<bool> {
        let directory = cache.join("writes");
        let path = directory.join("receipts.sqlite3");
        for parent in [cache, &directory] {
            if parent
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return Ok(false);
            }
            ensure_private_directory(parent)?;
        }
        let metadata = match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            result => result?,
        };
        validate_database_metadata(&metadata)?;
        ensure!(metadata.nlink() == 1 && metadata.mode() & 0o077 == 0);
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(std::time::Duration::from_millis(200))?;
        let existing: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM send_receipts WHERE outcome='unknown')
                 OR EXISTS(SELECT 1 FROM stop_receipts WHERE outcome='unknown')",
            [],
            |row| row.get(0),
        )?;
        // Profiles created by earlier helpers contain only send and stop receipts.
        if existing || !connection.table_exists(None, "creation_receipts")? {
            return Ok(existing);
        }
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM creation_receipts WHERE complete=0)",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn open(cache: &Path) -> Result<Self> {
        ensure_private_directory(cache)?;
        let directory = cache.join("writes");
        ensure_directory(&directory)?;
        set_private_directory(&directory)?;
        ensure_private_directory(&directory)?;
        let path = directory.join("receipts.sqlite3");
        ensure_database_file(&path)?;
        let store = Self { path };
        let connection = store.connect()?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS creation_receipts (
                request TEXT PRIMARY KEY,
                binding BLOB NOT NULL CHECK(length(binding)=32),
                thread TEXT,
                complete INTEGER NOT NULL DEFAULT 0 CHECK(complete IN (0,1)),
                CHECK(complete=0 OR thread IS NOT NULL)
            );
             CREATE TABLE IF NOT EXISTS stop_receipts (
                thread TEXT NOT NULL,
                request TEXT NOT NULL,
                turn TEXT NOT NULL,
                owner BLOB NOT NULL CHECK(length(owner)=32),
                outcome TEXT NOT NULL CHECK(outcome IN ('unknown','accepted','rejected')),
                PRIMARY KEY(thread, request)
            );
             CREATE TABLE IF NOT EXISTS send_receipts (
                thread TEXT NOT NULL,
                request TEXT NOT NULL,
                text BLOB NOT NULL CHECK(length(text)=32),
                owner BLOB NOT NULL CHECK(length(owner)=32),
                outcome TEXT NOT NULL CHECK(outcome IN ('unknown','accepted','rejected')),
                PRIMARY KEY(thread, request)
            )",
        )?;
        Ok(store)
    }

    pub fn reserve_creation(
        &self,
        request: Uuid,
        binding: &[u8; 32],
    ) -> Result<CreationReservation> {
        ensure!(!request.is_nil());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = request.to_string();
        let inserted = transaction.execute(
            "INSERT INTO creation_receipts(request,binding) VALUES (?1,?2) ON CONFLICT(request) DO NOTHING",
            params![id,binding],
        )?;
        let result = if inserted == 1 {
            CreationReservation::Reserved
        } else {
            let (stored, thread, complete): (Vec<u8>, Option<String>, bool) = transaction
                .query_row(
                    "SELECT binding,thread,complete FROM creation_receipts WHERE request=?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
            ensure!(stored == binding, "creation request identity changed");
            let thread = Uuid::parse_str(
                &thread.ok_or_else(|| anyhow::anyhow!("creation outcome unknown"))?,
            )?;
            ensure!(!thread.is_nil());
            CreationReservation::Recorded { thread, complete }
        };
        transaction.commit()?;
        Ok(result)
    }

    pub fn release_unsent_creation(&self, request: Uuid, binding: &[u8; 32]) -> Result<()> {
        let changed = self.connect()?.execute(
            "DELETE FROM creation_receipts WHERE request=?1 AND binding=?2 AND thread IS NULL AND complete=0",
            params![request.to_string(),binding],
        )?;
        ensure!(changed == 1, "creation receipt was not pending");
        Ok(())
    }

    pub fn record_created(&self, request: Uuid, binding: &[u8; 32], thread: Uuid) -> Result<()> {
        ensure!(!thread.is_nil());
        let changed = self.connect()?.execute(
            "UPDATE creation_receipts SET thread=?3 WHERE request=?1 AND binding=?2 AND thread IS NULL AND complete=0",
            params![request.to_string(),binding,thread.to_string()],
        )?;
        ensure!(changed == 1, "creation receipt changed");
        Ok(())
    }

    pub fn complete_creation(&self, request: Uuid, binding: &[u8; 32], thread: Uuid) -> Result<()> {
        let changed = self.connect()?.execute(
            "UPDATE creation_receipts SET complete=1 WHERE request=?1 AND binding=?2 AND thread=?3",
            params![request.to_string(), binding, thread.to_string()],
        )?;
        ensure!(changed == 1, "creation receipt changed");
        Ok(())
    }

    pub fn reserve(
        &self,
        owner: &CodexOwnerIdentity,
        request: Uuid,
        turn: &str,
    ) -> Result<Reservation> {
        owner.validate()?;
        ensure!(!request.is_nil(), "invalid stop request identity");
        ensure!(
            !turn.trim().is_empty() && turn.len() <= 256 && !turn.chars().any(char::is_control),
            "invalid stop turn identity"
        );
        let digest: [u8; 32] = Sha256::digest(serde_json::to_vec(owner)?).into();
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let send_exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM send_receipts WHERE thread=?1 AND request=?2)",
            params![owner.thread.thread_id.to_string(), request.to_string()],
            |row| row.get(0),
        )?;
        ensure!(!send_exists, "request identity was already used for a send");
        let existing = transaction
            .query_row(
                "SELECT turn, owner, outcome FROM stop_receipts WHERE thread=?1 AND request=?2",
                params![owner.thread.thread_id.to_string(), request.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((stored_turn, stored_owner, outcome)) = existing {
            ensure!(
                stored_turn == turn && stored_owner == digest,
                "stop request identity was reused for another operation"
            );
            transaction.commit()?;
            return Ok(Reservation::Previous(parse_delivery(&outcome)?));
        }
        transaction.execute(
            "INSERT INTO stop_receipts(thread,request,turn,owner,outcome)
             VALUES(?1,?2,?3,?4,'unknown')",
            params![
                owner.thread.thread_id.to_string(),
                request.to_string(),
                turn,
                &digest[..]
            ],
        )?;
        transaction.commit()?;
        Ok(Reservation::Reserved)
    }

    pub fn finish(
        &self,
        owner: &CodexOwnerIdentity,
        request: Uuid,
        turn: &str,
        delivery: Delivery,
    ) -> Result<()> {
        ensure!(
            delivery != Delivery::Unknown,
            "unknown stop outcome is immutable"
        );
        let digest: [u8; 32] = Sha256::digest(serde_json::to_vec(owner)?).into();
        let outcome = match delivery {
            Delivery::Accepted => "accepted",
            Delivery::Rejected => "rejected",
            Delivery::Unknown => unreachable!(),
        };
        let connection = self.connect()?;
        let changed = connection.execute(
            "UPDATE stop_receipts SET outcome=?5
             WHERE thread=?1 AND request=?2 AND turn=?3 AND owner=?4 AND outcome='unknown'",
            params![
                owner.thread.thread_id.to_string(),
                request.to_string(),
                turn,
                &digest[..],
                outcome
            ],
        )?;
        ensure!(changed == 1, "stop receipt changed or disappeared");
        Ok(())
    }

    pub fn reserve_send(
        &self,
        owner: &CodexOwnerIdentity,
        request: Uuid,
        text: &str,
    ) -> Result<Reservation> {
        owner.validate()?;
        ensure!(!request.is_nil(), "invalid send request identity");
        ensure!(
            !text.trim().is_empty() && text.chars().count() <= 100_000,
            "invalid remote message"
        );
        let owner_digest: [u8; 32] = Sha256::digest(serde_json::to_vec(owner)?).into();
        let text_digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stop_exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM stop_receipts WHERE thread=?1 AND request=?2)",
            params![owner.thread.thread_id.to_string(), request.to_string()],
            |row| row.get(0),
        )?;
        ensure!(!stop_exists, "request identity was already used for a stop");
        let existing = transaction
            .query_row(
                "SELECT text, owner, outcome FROM send_receipts WHERE thread=?1 AND request=?2",
                params![owner.thread.thread_id.to_string(), request.to_string()],
                |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((stored_text, stored_owner, outcome)) = existing {
            ensure!(
                stored_text == text_digest && stored_owner == owner_digest,
                "send request identity was reused for another operation"
            );
            transaction.commit()?;
            return Ok(Reservation::Previous(parse_delivery(&outcome)?));
        }
        transaction.execute(
            "INSERT INTO send_receipts(thread,request,text,owner,outcome)
             VALUES(?1,?2,?3,?4,'unknown')",
            params![
                owner.thread.thread_id.to_string(),
                request.to_string(),
                &text_digest[..],
                &owner_digest[..]
            ],
        )?;
        transaction.commit()?;
        Ok(Reservation::Reserved)
    }

    pub fn finish_send(
        &self,
        owner: &CodexOwnerIdentity,
        request: Uuid,
        text: &str,
        delivery: Delivery,
    ) -> Result<()> {
        ensure!(
            delivery != Delivery::Unknown,
            "unknown send outcome is immutable"
        );
        let owner_digest: [u8; 32] = Sha256::digest(serde_json::to_vec(owner)?).into();
        let text_digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let outcome = match delivery {
            Delivery::Accepted => "accepted",
            Delivery::Rejected => "rejected",
            Delivery::Unknown => unreachable!(),
        };
        let connection = self.connect()?;
        let changed = connection.execute(
            "UPDATE send_receipts SET outcome=?5
             WHERE thread=?1 AND request=?2 AND text=?3 AND owner=?4 AND outcome='unknown'",
            params![
                owner.thread.thread_id.to_string(),
                request.to_string(),
                &text_digest[..],
                &owner_digest[..],
                outcome
            ],
        )?;
        ensure!(changed == 1, "send receipt changed or disappeared");
        Ok(())
    }

    fn connect(&self) -> Result<Connection> {
        let connection = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(connection)
    }
}

fn ensure_directory(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "write receipt directory is not trusted"
            );
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(path)?;
                ensure!(
                    metadata.is_dir() && !metadata.file_type().is_symlink(),
                    "write receipt directory is not trusted"
                );
                Ok(())
            }
            Err(error) => Err(error.into()),
        },
        Err(error) => Err(error.into()),
    }
}

fn set_private_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() },
            "write receipt directory has an unexpected owner"
        );
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    let _ = path;
    Ok(())
}

fn ensure_private_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "write receipt directory is not trusted"
    );
    #[cfg(unix)]
    ensure!(
        metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0,
        "write receipt directory is not private"
    );
    Ok(())
}

fn ensure_database_file(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => validate_database_metadata(&metadata)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            match options.open(path) {
                Ok(file) => file.sync_all()?,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(path)?;
    validate_database_metadata(&metadata)?;
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn validate_database_metadata(metadata: &fs::Metadata) -> Result<()> {
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "write receipt database is not a regular file"
    );
    #[cfg(unix)]
    ensure!(
        metadata.uid() == unsafe { libc::geteuid() },
        "write receipt database has an unexpected owner"
    );
    Ok(())
}

fn parse_delivery(value: &str) -> Result<Delivery> {
    match value {
        "unknown" => Ok(Delivery::Unknown),
        "accepted" => Ok(Delivery::Accepted),
        "rejected" => Ok(Delivery::Rejected),
        _ => anyhow::bail!("invalid saved stop receipt"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use anyhow::Context;
    use bridge_domain::{
        CanonicalPath, DaemonProcessIdentity, PathFlavor, RuntimeOwnerIdentity,
        RuntimeSocketIdentity, Source, ThreadProvenance,
    };

    fn private_tempdir() -> Result<tempfile::TempDir> {
        let directory = tempfile::tempdir()?;
        #[cfg(unix)]
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700))?;
        Ok(directory)
    }

    fn owner() -> CodexOwnerIdentity {
        let home = CanonicalPath::new("/home/user/.codex", PathFlavor::Posix).unwrap();
        let image = CanonicalPath::new(
            "/home/user/.codex/packages/app-server-daemon/current/bin/codex",
            PathFlavor::Posix,
        )
        .unwrap();
        CodexOwnerIdentity {
            thread: ThreadProvenance {
                thread_id: Uuid::from_u128(1),
                source: Source::Cli,
                provider: "openai".into(),
                cwd: CanonicalPath::new("/home/user/project", PathFlavor::Posix).unwrap(),
            },
            runtime: RuntimeOwnerIdentity {
                codex_home: home.clone(),
                selected_executable: image.clone(),
                selected_version: "1.0.0".into(),
                daemon: DaemonProcessIdentity {
                    pid: 42,
                    creation_token: "100".into(),
                    image,
                    user_identity: "1000".into(),
                },
                socket: RuntimeSocketIdentity {
                    path: CanonicalPath::new(
                        "/home/user/.codex/app-server-control/app-server-control.sock",
                        PathFlavor::Posix,
                    )
                    .unwrap(),
                    peer_pid: 42,
                }
                .into(),
            },
            proxy_generation: 1,
        }
    }

    #[test]
    fn creation_reservations_survive_process_exit_and_bind_the_saved_thread() -> Result<()> {
        let dir = private_tempdir()?;
        let store = WriteReceipts::open(dir.path())?;
        let request = Uuid::new_v4();
        let binding = [7; 32];
        assert!(matches!(
            store.reserve_creation(request, &binding)?,
            CreationReservation::Reserved
        ));
        assert!(store.reserve_creation(request, &binding).is_err());
        store.release_unsent_creation(request, &binding)?;
        store.reserve_creation(request, &binding)?;
        let thread = Uuid::new_v4();
        store.record_created(request, &binding, thread)?;
        assert!(store.release_unsent_creation(request, &binding).is_err());
        drop(store);
        let store = WriteReceipts::open(dir.path())?;
        #[cfg(target_os = "linux")]
        assert!(WriteReceipts::has_unknown(dir.path())?);
        assert!(store.reserve_creation(request, &[6; 32]).is_err());
        assert!(
            matches!(store.reserve_creation(request,&binding)?,CreationReservation::Recorded{thread:id,complete:false} if id==thread)
        );
        assert!(
            store
                .complete_creation(request, &binding, Uuid::new_v4())
                .is_err()
        );
        store.complete_creation(request, &binding, thread)?;
        #[cfg(target_os = "linux")]
        assert!(!WriteReceipts::has_unknown(dir.path())?);
        assert!(
            matches!(store.reserve_creation(request,&binding)?,CreationReservation::Recorded{thread:id,complete:true} if id==thread)
        );
        Ok(())
    }

    #[test]
    fn unknown_receipt_is_never_reserved_for_a_second_dispatch() -> Result<()> {
        let temp = private_tempdir()?;
        let store = WriteReceipts::open(temp.path())?;
        let owner = owner();
        let request = Uuid::from_u128(2);
        assert!(matches!(
            store.reserve(&owner, request, "turn-1")?,
            Reservation::Reserved
        ));
        assert!(matches!(
            store.reserve(&owner, request, "turn-1")?,
            Reservation::Previous(Delivery::Unknown)
        ));
        assert!(store.reserve(&owner, request, "turn-2").is_err());
        Ok(())
    }

    #[test]
    fn completed_receipt_returns_the_saved_delivery_without_dispatch() -> Result<()> {
        let temp = private_tempdir()?;
        let store = WriteReceipts::open(temp.path())?;
        let owner = owner();
        let request = Uuid::from_u128(3);
        store.reserve(&owner, request, "turn-1")?;
        store.finish(&owner, request, "turn-1", Delivery::Accepted)?;
        assert!(matches!(
            store.reserve(&owner, request, "turn-1")?,
            Reservation::Previous(Delivery::Accepted)
        ));
        Ok(())
    }

    #[test]
    fn unknown_send_receipt_is_never_reserved_for_a_second_dispatch() -> Result<()> {
        let temp = private_tempdir()?;
        let store = WriteReceipts::open(temp.path())?;
        let owner = owner();
        let request = Uuid::from_u128(5);
        assert!(matches!(
            store.reserve_send(&owner, request, "fixture message")?,
            Reservation::Reserved
        ));
        assert!(matches!(
            store.reserve_send(&owner, request, "fixture message")?,
            Reservation::Previous(Delivery::Unknown)
        ));
        assert!(
            store
                .reserve_send(&owner, request, "different message")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn completed_send_receipt_returns_saved_delivery_without_dispatch() -> Result<()> {
        let temp = private_tempdir()?;
        let store = WriteReceipts::open(temp.path())?;
        let owner = owner();
        let request = Uuid::from_u128(6);
        store.reserve_send(&owner, request, "fixture message")?;
        store.finish_send(&owner, request, "fixture message", Delivery::Accepted)?;
        assert!(matches!(
            store.reserve_send(&owner, request, "fixture message")?,
            Reservation::Previous(Delivery::Accepted)
        ));
        Ok(())
    }

    #[test]
    fn request_identity_cannot_cross_between_stop_and_send() -> Result<()> {
        let temp = private_tempdir()?;
        let store = WriteReceipts::open(temp.path())?;
        let owner = owner();
        let stop_request = Uuid::from_u128(7);
        store.reserve(&owner, stop_request, "turn-1")?;
        assert!(
            store
                .reserve_send(&owner, stop_request, "fixture message")
                .is_err()
        );

        let send_request = Uuid::from_u128(8);
        store.reserve_send(&owner, send_request, "fixture message")?;
        assert!(store.reserve(&owner, send_request, "turn-1").is_err());
        Ok(())
    }

    #[test]
    fn unknown_receipt_survives_helper_cache_upgrade() -> Result<()> {
        let temp = private_tempdir()?;
        let state = temp.path().join(".local/state/codex-mobile-bridge");
        fs::create_dir_all(&state)?;
        #[cfg(unix)]
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
        let owner = owner();
        let request = Uuid::from_u128(4);
        let old_helper = WriteReceipts::open(&state)?;
        assert!(matches!(
            old_helper.reserve(&owner, request, "turn-1")?,
            Reservation::Reserved
        ));
        drop(old_helper);
        let upgraded_helper = WriteReceipts::open(&state)?;
        assert!(matches!(
            upgraded_helper.reserve(&owner, request, "turn-1")?,
            Reservation::Previous(Delivery::Unknown)
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn receipt_cache_rejects_public_permissions_without_repair() -> Result<()> {
        for mode in [0o755, 0o770, 0o707] {
            let temp = private_tempdir()?;
            fs::set_permissions(temp.path(), fs::Permissions::from_mode(mode))?;
            let error = WriteReceipts::open(temp.path())
                .err()
                .context("public receipt cache was accepted")?;
            assert_eq!(error.to_string(), "write receipt directory is not private");
            assert_eq!(fs::metadata(temp.path())?.mode() & 0o777, mode);
            assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn receipt_database_rejects_active_and_dangling_symlinks() -> Result<()> {
        use std::os::unix::fs::symlink;

        for dangling in [false, true] {
            let temp = private_tempdir()?;
            let cache = temp.path().join("cache");
            fs::create_dir(&cache)?;
            fs::set_permissions(&cache, fs::Permissions::from_mode(0o700))?;
            let writes = cache.join("writes");
            fs::create_dir(&writes)?;
            let database = writes.join("receipts.sqlite3");
            let target = if dangling {
                temp.path().join("missing.sqlite3")
            } else {
                let target = temp.path().join("outside.sqlite3");
                fs::write(&target, b"external")?;
                target
            };
            symlink(&target, &database)?;
            let error = WriteReceipts::open(&cache)
                .err()
                .context("linked receipt database was accepted")?;
            assert_eq!(
                error.to_string(),
                "write receipt database is not a regular file"
            );
            if !dangling {
                assert_eq!(fs::read(target)?, b"external");
            }
        }
        Ok(())
    }
}
