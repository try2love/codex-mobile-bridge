use super::Directory;
use super::receipts::open_connection;
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::path::PathBuf;
use uuid::Uuid;

#[cfg(windows)]
mod codex;
#[cfg(windows)]
pub use codex::CodexSwitchBackup;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountSwitchPhase {
    Reserved,
    Preflighted,
    Stopping,
    Applying,
    Starting,
    Verifying,
    Restoring,
    Complete,
    Restored,
    Failed,
    Interrupted,
}

impl AccountSwitchPhase {
    fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Preflighted => "preflighted",
            Self::Stopping => "stopping",
            Self::Applying => "applying",
            Self::Starting => "starting",
            Self::Verifying => "verifying",
            Self::Restoring => "restoring",
            Self::Complete => "complete",
            Self::Restored => "restored",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "reserved" => Ok(Self::Reserved),
            "preflighted" => Ok(Self::Preflighted),
            "stopping" => Ok(Self::Stopping),
            "applying" => Ok(Self::Applying),
            "starting" => Ok(Self::Starting),
            "verifying" => Ok(Self::Verifying),
            "restoring" => Ok(Self::Restoring),
            "complete" => Ok(Self::Complete),
            "restored" => Ok(Self::Restored),
            "failed" => Ok(Self::Failed),
            "interrupted" => Ok(Self::Interrupted),
            _ => anyhow::bail!("invalid saved account switch phase"),
        }
    }

    fn allows(self, next: Self) -> bool {
        match self {
            Self::Reserved => matches!(next, Self::Preflighted | Self::Failed),
            Self::Preflighted => {
                matches!(next, Self::Stopping | Self::Applying | Self::Failed)
            }
            Self::Stopping => matches!(next, Self::Applying | Self::Interrupted),
            // A stopped-only credential update verifies the installed file
            // directly. Live switches still pass through Starting.
            Self::Applying => matches!(
                next,
                Self::Starting | Self::Verifying | Self::Restoring | Self::Interrupted
            ),
            Self::Starting => {
                matches!(next, Self::Verifying | Self::Restoring | Self::Interrupted)
            }
            Self::Verifying => {
                matches!(next, Self::Complete | Self::Restoring | Self::Interrupted)
            }
            Self::Restoring => matches!(next, Self::Restored | Self::Interrupted),
            Self::Interrupted => next == Self::Restoring,
            Self::Complete | Self::Restored | Self::Failed => false,
        }
    }

    fn is_unresolved(self) -> bool {
        !matches!(self, Self::Complete | Self::Restored | Self::Failed)
    }
}

const TERMINAL_PHASES_SQL: &str = "'complete','restored','failed'";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountSwitchSnapshot {
    request_id: Uuid,
    target_id: String,
    source_fingerprint: [u8; 32],
    target_fingerprint: [u8; 32],
    phase: AccountSwitchPhase,
}

impl AccountSwitchSnapshot {
    pub fn request_id(&self) -> Uuid {
        self.request_id
    }

    pub fn target_id(&self) -> &str {
        &self.target_id
    }

    pub fn source_fingerprint(&self) -> [u8; 32] {
        self.source_fingerprint
    }

    pub fn target_fingerprint(&self) -> [u8; 32] {
        self.target_fingerprint
    }

    pub fn phase(&self) -> AccountSwitchPhase {
        self.phase
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountSwitchUnresolved {
    request_id: Uuid,
    target_id: String,
    phase: AccountSwitchPhase,
}

impl AccountSwitchUnresolved {
    pub fn request_id(&self) -> Uuid {
        self.request_id
    }

    pub fn target_id(&self) -> &str {
        &self.target_id
    }

    pub fn phase(&self) -> AccountSwitchPhase {
        self.phase
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AccountSwitchReservation {
    Reserved,
    Existing(AccountSwitchSnapshot),
}

pub struct AccountSwitchJournal(PathBuf);

impl AccountSwitchJournal {
    pub fn open(directory: &Directory) -> Result<Self> {
        let path = directory.root().join("receipts.sqlite");
        let connection = open_connection(&path)?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS account_switch_receipts (
                request TEXT PRIMARY KEY NOT NULL,
                target_id TEXT NOT NULL
                    CHECK(length(target_id)=32 AND target_id NOT GLOB '*[^0-9a-f]*'),
                source_fingerprint BLOB NOT NULL CHECK(length(source_fingerprint)=32),
                target_fingerprint BLOB NOT NULL CHECK(length(target_fingerprint)=32),
                phase TEXT NOT NULL CHECK(phase IN (
                    'reserved','preflighted','stopping','applying','starting','verifying',
                    'restoring','complete','restored','failed','interrupted'))
            );
             CREATE UNIQUE INDEX IF NOT EXISTS one_active_account_switch
             ON account_switch_receipts((1))
             WHERE phase IN (
                'reserved','preflighted','stopping','applying','starting','verifying',
                'restoring','interrupted')",
        )?;
        #[cfg(windows)]
        codex::initialize(&connection)?;
        #[cfg(windows)]
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS claude_switch_restore (
                request TEXT PRIMARY KEY NOT NULL,
                sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 1 AND 8392704)
            )",
        )?;
        Ok(Self(path))
    }

    pub fn reserve(
        &self,
        request_id: Uuid,
        target_id: &str,
        source_fingerprint: [u8; 32],
        target_fingerprint: [u8; 32],
    ) -> Result<AccountSwitchReservation> {
        self.reserve_with(
            request_id,
            target_id,
            source_fingerprint,
            target_fingerprint,
            |_| Ok(()),
        )
    }

    fn reserve_with(
        &self,
        request_id: Uuid,
        target_id: &str,
        source_fingerprint: [u8; 32],
        target_fingerprint: [u8; 32],
        prepare: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<()>,
    ) -> Result<AccountSwitchReservation> {
        ensure!(
            !request_id.is_nil(),
            "invalid account switch request identity"
        );
        validate_target_id(target_id)?;
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let inserted = transaction
            .execute(
                "INSERT INTO account_switch_receipts
             (request,target_id,source_fingerprint,target_fingerprint,phase)
             VALUES (?1,?2,?3,?4,'reserved') ON CONFLICT(request) DO NOTHING",
                params![
                    request_id.to_string(),
                    target_id,
                    &source_fingerprint[..],
                    &target_fingerprint[..]
                ],
            )
            .map_err(|error| match error {
                rusqlite::Error::SqliteFailure(ref code, _)
                    if code.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    anyhow::anyhow!("another account switch is pending or awaiting recovery")
                }
                error => anyhow::Error::new(error),
            })?;
        if inserted == 1 {
            prepare(&transaction)?;
            transaction.commit()?;
            return Ok(AccountSwitchReservation::Reserved);
        }
        let snapshot = read_snapshot(&transaction, request_id)?
            .context("account switch receipt disappeared")?;
        verify_binding(
            &snapshot,
            target_id,
            &source_fingerprint,
            &target_fingerprint,
        )?;
        transaction.commit()?;
        Ok(AccountSwitchReservation::Existing(snapshot))
    }

    pub fn current(&self, request_id: Uuid) -> Result<Option<AccountSwitchSnapshot>> {
        ensure!(
            !request_id.is_nil(),
            "invalid account switch request identity"
        );
        let connection = open_connection(&self.0)?;
        read_snapshot(&connection, request_id)
    }

    pub fn unresolved(&self) -> Result<Vec<AccountSwitchUnresolved>> {
        let connection = open_connection(&self.0)?;
        let mut statement = connection.prepare(&format!(
            "SELECT request,target_id,phase
             FROM account_switch_receipts
             WHERE phase NOT IN ({TERMINAL_PHASES_SQL})
             ORDER BY request"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.map(|row| {
            let (request, target_id, phase) = row?;
            let request_id = Uuid::parse_str(&request)
                .with_context(|| format!("invalid saved account switch request {request}"))?;
            ensure!(
                !request_id.is_nil(),
                "invalid saved account switch request identity"
            );
            validate_target_id(&target_id)?;
            let phase = AccountSwitchPhase::parse(&phase)?;
            ensure!(phase.is_unresolved(), "invalid saved account switch phase");
            Ok(AccountSwitchUnresolved {
                request_id,
                target_id,
                phase,
            })
        })
        .collect()
    }

    pub fn has_unresolved(&self) -> Result<bool> {
        let connection = open_connection(&self.0)?;
        let mut statement = connection.prepare(&format!(
            "SELECT phase
             FROM account_switch_receipts
             WHERE phase NOT IN ({TERMINAL_PHASES_SQL})"
        ))?;
        let mut phases = statement.query_map([], |row| row.get::<_, String>(0))?;
        phases.try_fold(false, |has_unresolved, phase| {
            let phase = AccountSwitchPhase::parse(&phase?)?;
            ensure!(phase.is_unresolved(), "invalid saved account switch phase");
            Ok(has_unresolved || phase.is_unresolved())
        })
    }

    // The three native Claude selectors span two directories. Keep the original
    // bytes only until the atomic receipt transition to a terminal phase.
    #[cfg(windows)]
    pub fn save_claude_restore(&self, request: Uuid, bytes: &[u8]) -> Result<()> {
        let sealed = crate::zcode_login_dpapi::protect_private_data(
            bytes,
            request.as_bytes(),
            8 * 1024 * 1024,
        )?;
        let connection = open_connection(&self.0)?;
        let inserted = connection.execute(
            "INSERT INTO claude_switch_restore(request, sealed)
             SELECT request, ?2 FROM account_switch_receipts WHERE request=?1 AND phase='reserved'",
            params![request.to_string(), sealed],
        )?;
        ensure!(inserted == 1, "Claude 接入回执已变化");
        Ok(())
    }

    #[cfg(windows)]
    pub fn claude_restore(&self, request: Uuid) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>> {
        let connection = open_connection(&self.0)?;
        let sealed: Option<Vec<u8>> = connection
            .query_row(
                "SELECT sealed FROM claude_switch_restore WHERE request=?1",
                [request.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        sealed
            .map(|bytes| {
                crate::zcode_login_dpapi::unprotect_private_data(
                    &bytes,
                    request.as_bytes(),
                    8 * 1024 * 1024,
                )
            })
            .transpose()
    }

    pub fn advance(
        &self,
        request_id: Uuid,
        target_id: &str,
        source_fingerprint: [u8; 32],
        target_fingerprint: [u8; 32],
        expected: AccountSwitchPhase,
        next: AccountSwitchPhase,
    ) -> Result<()> {
        ensure!(
            !request_id.is_nil(),
            "invalid account switch request identity"
        );
        validate_target_id(target_id)?;
        ensure!(
            expected.allows(next),
            "invalid account switch phase transition"
        );
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let snapshot = read_snapshot(&transaction, request_id)?
            .context("account switch reservation is missing")?;
        verify_binding(
            &snapshot,
            target_id,
            &source_fingerprint,
            &target_fingerprint,
        )?;
        ensure!(
            snapshot.phase == expected,
            "account switch phase changed before transition"
        );
        let changed = transaction.execute(
            "UPDATE account_switch_receipts SET phase=?5
             WHERE request=?1 AND target_id=?2 AND source_fingerprint=?3
               AND target_fingerprint=?4 AND phase=?6",
            params![
                request_id.to_string(),
                target_id,
                &source_fingerprint[..],
                &target_fingerprint[..],
                next.as_str(),
                expected.as_str()
            ],
        )?;
        ensure!(changed == 1, "account switch receipt changed concurrently");
        #[cfg(windows)]
        if !next.is_unresolved() {
            codex::finish(&transaction, request_id, next)?;
            transaction.execute(
                "DELETE FROM claude_switch_restore WHERE request=?1",
                [request_id.to_string()],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}

fn validate_target_id(target_id: &str) -> Result<()> {
    ensure!(
        target_id.len() == 32
            && target_id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
        "invalid saved account identity"
    );
    Ok(())
}

fn verify_binding(
    snapshot: &AccountSwitchSnapshot,
    target_id: &str,
    source_fingerprint: &[u8; 32],
    target_fingerprint: &[u8; 32],
) -> Result<()> {
    ensure!(
        snapshot.target_id == target_id,
        "account switch request identity was reused for another target"
    );
    ensure!(
        snapshot.source_fingerprint == *source_fingerprint
            && snapshot.target_fingerprint == *target_fingerprint,
        "account switch request binding changed"
    );
    Ok(())
}

fn read_snapshot(
    connection: &rusqlite::Connection,
    request_id: Uuid,
) -> Result<Option<AccountSwitchSnapshot>> {
    let row = connection
        .query_row(
            "SELECT target_id,source_fingerprint,target_fingerprint,phase
             FROM account_switch_receipts WHERE request=?1",
            [request_id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    row.map(|(target_id, source, target, phase)| {
        let source_fingerprint: [u8; 32] = source
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid saved source fingerprint"))?;
        let target_fingerprint: [u8; 32] = target
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid saved target fingerprint"))?;
        Ok(AccountSwitchSnapshot {
            request_id,
            target_id,
            source_fingerprint,
            target_fingerprint,
            phase: AccountSwitchPhase::parse(&phase)?,
        })
    })
    .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    const TARGET_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn open_journal(root: &std::path::Path) -> Result<AccountSwitchJournal> {
        let directory = Directory::open(root.join("profile"))?;
        AccountSwitchJournal::open(&directory)
    }

    fn binding() -> ([u8; 32], [u8; 32]) {
        ([1; 32], [2; 32])
    }

    #[test]
    fn reserves_once_and_rejects_request_rebinding() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = open_journal(root.path())?;
        let request_id = Uuid::new_v4();
        let (source, target) = binding();

        assert_eq!(
            journal.reserve(request_id, TARGET_ID, source, target)?,
            AccountSwitchReservation::Reserved
        );
        let existing = journal.reserve(request_id, TARGET_ID, source, target)?;
        let AccountSwitchReservation::Existing(snapshot) = existing else {
            anyhow::bail!("a repeated account switch request was reserved twice");
        };
        assert_eq!(snapshot.phase(), AccountSwitchPhase::Reserved);
        assert!(
            journal
                .reserve(
                    request_id,
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    source,
                    target
                )
                .is_err()
        );
        assert!(
            journal
                .reserve(request_id, TARGET_ID, [3; 32], target)
                .is_err()
        );
        assert!(
            journal
                .reserve(request_id, TARGET_ID, source, [4; 32])
                .is_err()
        );
        assert!(
            journal
                .reserve(
                    Uuid::new_v4(),
                    "cccccccccccccccccccccccccccccccc",
                    source,
                    target
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn applying_phase_receipt_persists_to_terminal_complete() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = open_journal(root.path())?;
        let request_id = Uuid::new_v4();
        let (source, target) = binding();
        journal.reserve(request_id, TARGET_ID, source, target)?;
        for (expected, next) in [
            (
                AccountSwitchPhase::Reserved,
                AccountSwitchPhase::Preflighted,
            ),
            (
                AccountSwitchPhase::Preflighted,
                AccountSwitchPhase::Applying,
            ),
            (AccountSwitchPhase::Applying, AccountSwitchPhase::Starting),
            (AccountSwitchPhase::Starting, AccountSwitchPhase::Verifying),
            (AccountSwitchPhase::Verifying, AccountSwitchPhase::Complete),
        ] {
            journal.advance(request_id, TARGET_ID, source, target, expected, next)?;
        }
        drop(journal);

        let reopened = open_journal(root.path())?;
        let snapshot = reopened
            .current(request_id)?
            .context("receipt should persist")?;
        assert_eq!(snapshot.phase(), AccountSwitchPhase::Complete);
        assert_eq!(
            reopened.reserve(request_id, TARGET_ID, source, target)?,
            AccountSwitchReservation::Existing(snapshot)
        );
        assert_eq!(
            reopened.reserve(Uuid::new_v4(), TARGET_ID, source, target)?,
            AccountSwitchReservation::Reserved
        );
        Ok(())
    }

    #[test]
    fn unresolved_projection_covers_active_recovery_and_terminal_phases() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = open_journal(root.path())?;
        let request_id = Uuid::new_v4();
        let (source, target) = binding();

        assert!(!journal.has_unresolved()?);
        assert!(journal.unresolved()?.is_empty());
        journal.reserve(request_id, TARGET_ID, source, target)?;
        let unresolved = journal.unresolved()?;
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].request_id(), request_id);
        assert_eq!(unresolved[0].target_id(), TARGET_ID);
        assert_eq!(unresolved[0].phase(), AccountSwitchPhase::Reserved);
        assert!(journal.has_unresolved()?);

        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Reserved,
            AccountSwitchPhase::Preflighted,
        )?;
        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Preflighted,
            AccountSwitchPhase::Applying,
        )?;
        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Applying,
            AccountSwitchPhase::Interrupted,
        )?;
        assert_eq!(
            journal.unresolved()?.as_slice(),
            [AccountSwitchUnresolved {
                request_id,
                target_id: TARGET_ID.to_owned(),
                phase: AccountSwitchPhase::Interrupted,
            }]
        );
        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Interrupted,
            AccountSwitchPhase::Restoring,
        )?;
        assert_eq!(
            journal.unresolved()?[0].phase(),
            AccountSwitchPhase::Restoring
        );
        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Restoring,
            AccountSwitchPhase::Restored,
        )?;
        assert!(!journal.has_unresolved()?);
        assert!(journal.unresolved()?.is_empty());

        let failed_request = Uuid::new_v4();
        journal.reserve(failed_request, TARGET_ID, source, target)?;
        journal.advance(
            failed_request,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Reserved,
            AccountSwitchPhase::Failed,
        )?;
        assert!(!journal.has_unresolved()?);
        assert!(journal.unresolved()?.is_empty());

        let complete_request = Uuid::new_v4();
        journal.reserve(complete_request, TARGET_ID, source, target)?;
        for (expected, next) in [
            (
                AccountSwitchPhase::Reserved,
                AccountSwitchPhase::Preflighted,
            ),
            (
                AccountSwitchPhase::Preflighted,
                AccountSwitchPhase::Applying,
            ),
            (AccountSwitchPhase::Applying, AccountSwitchPhase::Starting),
            (AccountSwitchPhase::Starting, AccountSwitchPhase::Verifying),
            (AccountSwitchPhase::Verifying, AccountSwitchPhase::Complete),
        ] {
            journal.advance(complete_request, TARGET_ID, source, target, expected, next)?;
        }
        assert!(!journal.has_unresolved()?);
        assert!(journal.unresolved()?.is_empty());
        Ok(())
    }

    #[test]
    fn unresolved_queries_fail_closed_on_unknown_saved_phase() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = open_journal(root.path())?;
        let request_id = Uuid::new_v4();
        let (source, target) = binding();
        journal.reserve(request_id, TARGET_ID, source, target)?;

        let connection = open_connection(&journal.0)?;
        connection.execute_batch("PRAGMA ignore_check_constraints = ON;")?;
        connection.execute(
            "UPDATE account_switch_receipts SET phase='unknown' WHERE request=?1",
            [request_id.to_string()],
        )?;

        assert!(journal.has_unresolved().is_err());
        assert!(journal.unresolved().is_err());
        Ok(())
    }

    #[test]
    fn interrupted_switch_can_only_enter_explicit_restore_path() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = open_journal(root.path())?;
        let request_id = Uuid::new_v4();
        let (source, target) = binding();
        journal.reserve(request_id, TARGET_ID, source, target)?;
        for (expected, next) in [
            (
                AccountSwitchPhase::Reserved,
                AccountSwitchPhase::Preflighted,
            ),
            (
                AccountSwitchPhase::Preflighted,
                AccountSwitchPhase::Stopping,
            ),
            (
                AccountSwitchPhase::Stopping,
                AccountSwitchPhase::Interrupted,
            ),
        ] {
            journal.advance(request_id, TARGET_ID, source, target, expected, next)?;
        }
        let existing = journal.reserve(request_id, TARGET_ID, source, target)?;
        let AccountSwitchReservation::Existing(snapshot) = existing else {
            anyhow::bail!("an interrupted request must not be reserved again");
        };
        assert_eq!(snapshot.phase(), AccountSwitchPhase::Interrupted);
        assert!(
            journal
                .reserve(
                    Uuid::new_v4(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    source,
                    target
                )
                .is_err()
        );
        assert!(
            journal
                .advance(
                    request_id,
                    TARGET_ID,
                    source,
                    target,
                    AccountSwitchPhase::Interrupted,
                    AccountSwitchPhase::Applying
                )
                .is_err()
        );
        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Interrupted,
            AccountSwitchPhase::Restoring,
        )?;
        journal.advance(
            request_id,
            TARGET_ID,
            source,
            target,
            AccountSwitchPhase::Restoring,
            AccountSwitchPhase::Restored,
        )?;
        assert!(
            journal
                .advance(
                    request_id,
                    TARGET_ID,
                    source,
                    target,
                    AccountSwitchPhase::Restored,
                    AccountSwitchPhase::Applying
                )
                .is_err()
        );
        assert_eq!(
            journal.reserve(
                Uuid::new_v4(),
                "cccccccccccccccccccccccccccccccc",
                source,
                target
            )?,
            AccountSwitchReservation::Reserved
        );
        Ok(())
    }

    #[test]
    fn invalid_or_stale_transitions_leave_the_receipt_unchanged() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = open_journal(root.path())?;
        let request_id = Uuid::new_v4();
        let (source, target) = binding();
        journal.reserve(request_id, TARGET_ID, source, target)?;
        assert!(
            journal
                .advance(
                    request_id,
                    TARGET_ID,
                    source,
                    target,
                    AccountSwitchPhase::Reserved,
                    AccountSwitchPhase::Complete
                )
                .is_err()
        );
        assert!(
            journal
                .advance(
                    request_id,
                    TARGET_ID,
                    source,
                    target,
                    AccountSwitchPhase::Preflighted,
                    AccountSwitchPhase::Stopping
                )
                .is_err()
        );
        assert_eq!(
            journal.current(request_id)?.unwrap().phase(),
            AccountSwitchPhase::Reserved
        );
        Ok(())
    }

    #[test]
    fn concurrent_duplicate_reservations_have_one_winner() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = Arc::new(open_journal(root.path())?);
        let request_id = Uuid::new_v4();
        let (source, target) = binding();
        let barrier = Arc::new(Barrier::new(3));
        let reserved = Arc::new(AtomicUsize::new(0));
        let mut workers = Vec::new();
        for _ in 0..2 {
            let journal = journal.clone();
            let barrier = barrier.clone();
            let reserved = reserved.clone();
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                if journal
                    .reserve(request_id, TARGET_ID, source, target)
                    .unwrap()
                    == AccountSwitchReservation::Reserved
                {
                    reserved.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        barrier.wait();
        for worker in workers {
            worker.join().expect("reservation worker failed");
        }
        assert_eq!(reserved.load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[test]
    fn concurrent_different_requests_are_serialized() -> Result<()> {
        let root = tempfile::tempdir()?;
        let journal = Arc::new(open_journal(root.path())?);
        let barrier = Arc::new(Barrier::new(3));
        let requests = [
            (Uuid::new_v4(), "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            (Uuid::new_v4(), "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        ];
        let mut workers = Vec::new();
        for (request_id, target_id) in requests {
            let journal = journal.clone();
            let barrier = barrier.clone();
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                journal.reserve(request_id, target_id, [1; 32], [2; 32])
            }));
        }
        barrier.wait();
        let outcomes = workers
            .into_iter()
            .map(|worker| worker.join().expect("reservation worker failed"))
            .collect::<Vec<_>>();
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, Ok(AccountSwitchReservation::Reserved)))
                .count(),
            1
        );
        assert_eq!(
            outcomes.iter().filter(|outcome| outcome.is_err()).count(),
            1
        );
        Ok(())
    }
}
