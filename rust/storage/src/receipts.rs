use anyhow::{Result, ensure};
use bridge_app::{DispatchFailure, Receipts};
use bridge_domain::{AntigravityModel, CodexOwnerIdentity, Delivery, Operation};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

mod antigravity_queue;
mod cli_release;
mod codex_launch;
pub use antigravity_queue::{AntigravityQueue, QueueChange, QueueMode};
pub use codex_launch::CodexLaunchReservation;

pub struct Journal(PathBuf);

struct ArchiveScope<'a> {
    observed: [u8; 32],
    target: [u8; 32],
    members: &'a [Uuid],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreationReservation {
    Reserved,
    Unknown,
    Created { thread_id: Uuid, complete: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudeOperationReceipt {
    Reserved,
    Unknown,
    Accepted,
    Rejected,
}

struct CreationRow {
    intent_fingerprint: Vec<u8>,
    runtime_fingerprint: Vec<u8>,
    state: String,
    thread_id: Option<String>,
}

impl Journal {
    pub fn open(directory: &super::Directory) -> Result<Self> {
        let path = directory.root().join("receipts.sqlite");
        let mut connection = open_connection(&path)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // SQLite can't extend the old CHECK constraint in place. Keep the
        // original operation keys and unknown outcomes in the same transaction.
        let legacy_claude: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='claude_operations'
             AND instr(sql, ?1) = 0)",
            ["'archive'"],
            |row| row.get(0),
        )?;
        if legacy_claude {
            transaction.execute_batch(
                "ALTER TABLE claude_operations RENAME TO claude_operations_previous",
            )?;
        }
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS receipts (
                host TEXT NOT NULL, thread TEXT NOT NULL, submission TEXT NOT NULL,
                fingerprint BLOB NOT NULL, outcome TEXT NOT NULL, owner_fingerprint BLOB,
                operation_kind TEXT, continuation_target BLOB,
                PRIMARY KEY(host, thread, submission));
             CREATE TABLE IF NOT EXISTS resume_attempts (
                host TEXT NOT NULL, thread TEXT NOT NULL, state TEXT NOT NULL,
                PRIMARY KEY(host, thread));
             CREATE TABLE IF NOT EXISTS cli_releases (
                profile BLOB NOT NULL, request TEXT NOT NULL, connection TEXT NOT NULL,
                instance TEXT NOT NULL, item TEXT NOT NULL,
                PRIMARY KEY(profile, request, connection));
             CREATE INDEX IF NOT EXISTS cli_release_connection ON cli_releases(profile, connection);
             CREATE TABLE IF NOT EXISTS creation_receipts (
                request TEXT PRIMARY KEY NOT NULL,
                intent_fingerprint BLOB NOT NULL CHECK(length(intent_fingerprint)=32),
                runtime_fingerprint BLOB NOT NULL CHECK(length(runtime_fingerprint)=32),
                state TEXT NOT NULL CHECK(state IN ('pending','created','complete')),
                thread_id TEXT,
                CHECK((state='pending' AND thread_id IS NULL) OR
                      (state IN ('created','complete') AND thread_id IS NOT NULL)));
             CREATE TABLE IF NOT EXISTS async_question_skips (
                host TEXT NOT NULL,
                codex_home BLOB NOT NULL CHECK(length(codex_home)=32),
                thread TEXT NOT NULL,
                request TEXT NOT NULL,
                question TEXT NOT NULL,
                PRIMARY KEY(host,codex_home,thread,request,question));
             CREATE TABLE IF NOT EXISTS antigravity_operations (
                operation TEXT PRIMARY KEY NOT NULL,
                target BLOB NOT NULL UNIQUE CHECK(length(target)=32),
                intent BLOB NOT NULL CHECK(length(intent)=32),
                accepted INTEGER NOT NULL DEFAULT 0 CHECK(accepted IN (0,1)));
             CREATE TABLE IF NOT EXISTS antigravity_models (
                account TEXT NOT NULL CHECK(length(account)=64), session TEXT NOT NULL,
                model TEXT NOT NULL, effort TEXT NOT NULL, native TEXT NOT NULL,
                PRIMARY KEY(account,session));
             CREATE TABLE IF NOT EXISTS antigravity_queue (
                id TEXT PRIMARY KEY NOT NULL REFERENCES antigravity_operations(operation),
                account TEXT NOT NULL, session TEXT NOT NULL, binding TEXT NOT NULL,
                turn BLOB NOT NULL CHECK(length(turn)=32),
                mode TEXT NOT NULL CHECK(mode IN ('queue','steer')),
                body TEXT NOT NULL, created INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS antigravity_pending ON antigravity_queue(account,session);
             CREATE TABLE IF NOT EXISTS claude_operations (
                session TEXT NOT NULL,
                operation TEXT NOT NULL,
                kind TEXT NOT NULL CHECK(kind IN ('resume','send','stop','respond','settings','rename','compact','archive')),
                fingerprint BLOB NOT NULL CHECK(length(fingerprint)=32),
                outcome TEXT NOT NULL CHECK(outcome IN ('unknown','accepted','rejected')),
                archive_target BLOB CHECK((kind='archive' AND archive_target IS NOT NULL AND length(archive_target)=32)
                    OR (kind<>'archive' AND archive_target IS NULL)),
                PRIMARY KEY(session, operation))",
        )?;
        if legacy_claude {
            transaction.execute_batch(
                "INSERT INTO claude_operations(session,operation,kind,fingerprint,outcome)
                 SELECT session,operation,kind,fingerprint,outcome FROM claude_operations_previous;
                 DROP TABLE claude_operations_previous;",
            )?;
        }
        let columns = transaction
            .prepare("PRAGMA table_info(receipts)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !columns.iter().any(|column| column == "owner_fingerprint") {
            transaction.execute_batch("ALTER TABLE receipts ADD COLUMN owner_fingerprint BLOB")?;
        }
        if !columns.iter().any(|column| column == "operation_kind") {
            transaction.execute_batch("ALTER TABLE receipts ADD COLUMN operation_kind TEXT")?;
        }
        if !columns.iter().any(|column| column == "continuation_target") {
            transaction
                .execute_batch("ALTER TABLE receipts ADD COLUMN continuation_target BLOB")?;
        }
        transaction.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS one_continuation_per_turn
             ON receipts(host,thread,continuation_target) WHERE continuation_target IS NOT NULL",
        )?;
        codex_launch::initialize(&transaction)?;
        transaction.commit()?;
        Ok(Self(path))
    }

    pub fn antigravity_model(
        &self,
        account: &str,
        session: &str,
    ) -> Result<Option<AntigravityModel>> {
        let connection = open_connection(&self.0)?;
        Ok(connection.query_row(
            "SELECT model,effort,native FROM antigravity_models WHERE account=?1 AND session=?2",
            params![account,session],
            |row| Ok(AntigravityModel {model: row.get(0)?, effort: row.get(1)?, native: row.get(2)?}),
        ).optional()?)
    }

    /// Preferences and their operation IDs commit together. Repeating an old
    /// request must not overwrite a newer selection, even after a restart.
    pub fn save_antigravity_model(
        &self,
        operation: Uuid,
        account: &str,
        session: &str,
        selection: &AntigravityModel,
    ) -> Result<()> {
        ensure!(
            !operation.is_nil()
                && account.len() == 64
                && account.bytes().all(|b| b.is_ascii_hexdigit())
        );
        ensure!(Uuid::parse_str(session)?.get_version_num() == 5);
        let target: [u8; 32] = Sha256::digest(serde_json::to_vec(&("settings", operation))?).into();
        let intent: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(account, session, selection))?).into();
        let mut connection = open_connection(&self.0)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let inserted = tx.execute(
            "INSERT INTO antigravity_operations(operation,target,intent,accepted) VALUES (?1,?2,?3,1) ON CONFLICT DO NOTHING",
            params![operation.to_string(),target,intent],
        )?;
        if inserted == 0 {
            ensure!(tx.query_row(
                "SELECT accepted FROM antigravity_operations WHERE operation=?1 AND target=?2 AND intent=?3",
                params![operation.to_string(),target,intent], |row| row.get::<_,bool>(0),
            )?);
        } else {
            tx.execute(
                "INSERT INTO antigravity_models(account,session,model,effort,native) VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(account,session) DO UPDATE SET model=excluded.model, effort=excluded.effort, native=excluded.native",
                params![account,session,selection.model,selection.effort,selection.native],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Hold the native step across retries, including a new browser request ID
    /// for the same step. No answer text or authentication material is stored.
    /// Targets include the provider namespace. Retain the existing SQLite table
    /// and queue foreign key so old reservations survive an upgrade.
    pub fn reserve_native_step(
        &self,
        operation: Uuid,
        target: [u8; 32],
        intent: [u8; 32],
    ) -> Result<Option<bool>> {
        ensure!(!operation.is_nil());
        let mut connection = open_connection(&self.0)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let inserted=tx.execute("INSERT INTO antigravity_operations(operation,target,intent) VALUES (?1,?2,?3) ON CONFLICT DO NOTHING",params![operation.to_string(),target,intent])?;
        let previous = if inserted == 1 {
            None
        } else {
            Some(tx.query_row("SELECT accepted FROM antigravity_operations WHERE operation=?1 AND target=?2 AND intent=?3",params![operation.to_string(),target,intent],|row|row.get(0))?)
        };
        tx.commit()?;
        Ok(previous)
    }

    /// Only the holder of a new reservation may release it, and only before
    /// handing the first byte to the native client. A crash remains unknown.
    pub fn cancel_prepared_native_step(
        &self,
        operation: Uuid,
        target: [u8; 32],
        intent: [u8; 32],
    ) -> Result<()> {
        let connection = open_connection(&self.0)?;
        ensure!(connection.execute("DELETE FROM antigravity_operations WHERE operation=?1 AND target=?2 AND intent=?3 AND accepted=0",params![operation.to_string(),target,intent])?==1);
        Ok(())
    }

    pub fn finish_native_step(
        &self,
        operation: Uuid,
        target: [u8; 32],
        intent: [u8; 32],
    ) -> Result<()> {
        let connection = open_connection(&self.0)?;
        ensure!(connection.execute("UPDATE antigravity_operations SET accepted=1 WHERE operation=?1 AND target=?2 AND intent=?3 AND accepted=0",params![operation.to_string(),target,intent])?==1,"原生操作回执已变化");
        Ok(())
    }

    /// A user may change the model several times before the next native turn.
    /// Retire the target only after read-back confirms the selection. The
    /// operation UUID stays occupied, including across restarts.
    pub fn finish_native_setting(
        &self,
        operation: Uuid,
        target: [u8; 32],
        intent: [u8; 32],
    ) -> Result<()> {
        let closed: [u8; 32] = Sha256::digest(format!("confirmed-setting:{operation}")).into();
        let connection = open_connection(&self.0)?;
        ensure!(
            connection.execute(
                "UPDATE antigravity_operations SET accepted=1, target=?4
             WHERE operation=?1 AND target=?2 AND intent=?3 AND accepted=0",
                params![operation.to_string(), target, intent, closed],
            )? == 1,
            "模型操作回执已变化"
        );
        Ok(())
    }

    pub fn reserve_claude_operation(
        &self,
        session: Uuid,
        operation: Uuid,
        kind: &str,
        fingerprint: [u8; 32],
    ) -> Result<ClaudeOperationReceipt> {
        ensure!(
            matches!(
                kind,
                "resume" | "send" | "stop" | "respond" | "settings" | "rename" | "compact"
            ),
            "invalid Claude operation kind"
        );
        self.reserve_claude(session, operation, kind, fingerprint, None)
    }

    pub fn reserve_claude_archive(
        &self,
        session: Uuid,
        operation: Uuid,
        fingerprint: [u8; 32],
        observed: [u8; 32],
        target: [u8; 32],
        members: &[Uuid],
    ) -> Result<ClaudeOperationReceipt> {
        ensure!(
            members.contains(&session) && members.len() <= 4096,
            "Claude 归档范围无效"
        );
        self.reserve_claude(
            session,
            operation,
            "archive",
            fingerprint,
            Some(ArchiveScope {
                observed,
                target,
                members,
            }),
        )
    }

    fn reserve_claude(
        &self,
        session: Uuid,
        operation: Uuid,
        kind: &str,
        fingerprint: [u8; 32],
        archive: Option<ArchiveScope<'_>>,
    ) -> Result<ClaudeOperationReceipt> {
        ensure!(
            !session.is_nil() && !operation.is_nil(),
            "invalid Claude operation identity"
        );
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(scope) = &archive {
            transaction.execute(
                "UPDATE claude_operations SET outcome='accepted' WHERE session=?1 AND kind='archive'
                 AND outcome='unknown' AND archive_target=?2",
                params![session.to_string(), &scope.observed[..]],
            )?;
            let mut pending = transaction.prepare(
                "SELECT EXISTS(SELECT 1 FROM claude_operations WHERE session=?1
                 AND outcome='unknown' AND NOT (session=?2 AND operation=?3))
                 OR EXISTS(SELECT 1 FROM creation_receipts WHERE runtime_fingerprint=?4 AND state='pending')",
            )?;
            for member in scope.members {
                let runtime = Sha256::digest(member.as_bytes());
                let unresolved: bool = pending.query_row(
                    params![
                        member.to_string(),
                        session.to_string(),
                        operation.to_string(),
                        &runtime[..]
                    ],
                    |row| row.get(0),
                )?;
                ensure!(!unresolved, "Claude 会话或子会话还有待核对的操作");
            }
        }
        if matches!(kind, "rename" | "compact") {
            let pending: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM claude_operations
                 WHERE session=?1 AND operation<>?2 AND kind=?3 AND outcome='unknown')",
                params![session.to_string(), operation.to_string(), kind],
                |row| row.get(0),
            )?;
            ensure!(!pending, "原会话还有待核对的 Claude {kind} 请求");
        }
        let inserted = transaction.execute(
            "INSERT INTO claude_operations(session,operation,kind,fingerprint,outcome,archive_target)
             VALUES (?1,?2,?3,?4,'unknown',?5) ON CONFLICT DO NOTHING",
            params![
                session.to_string(),
                operation.to_string(),
                kind,
                &fingerprint[..],
                archive.as_ref().map(|scope| &scope.target[..])
            ],
        )?;
        if inserted == 1 {
            transaction.commit()?;
            return Ok(ClaudeOperationReceipt::Reserved);
        }
        let (previous_kind, previous_fingerprint, outcome): (String, Vec<u8>, String) = transaction.query_row(
            "SELECT kind,fingerprint,outcome FROM claude_operations WHERE session=?1 AND operation=?2",
            params![session.to_string(), operation.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        ensure!(
            previous_kind == kind,
            "Claude operation ID reused for another operation"
        );
        ensure!(
            previous_fingerprint == fingerprint,
            "Claude operation ID reused with different content"
        );
        let receipt = match outcome.as_str() {
            "unknown" => ClaudeOperationReceipt::Unknown,
            "accepted" => ClaudeOperationReceipt::Accepted,
            "rejected" => ClaudeOperationReceipt::Rejected,
            _ => anyhow::bail!("invalid saved Claude operation receipt"),
        };
        transaction.commit()?;
        Ok(receipt)
    }

    pub fn finish_claude_operation(
        &self,
        session: Uuid,
        operation: Uuid,
        kind: &str,
        fingerprint: [u8; 32],
        outcome: ClaudeOperationReceipt,
    ) -> Result<()> {
        ensure!(
            matches!(
                outcome,
                ClaudeOperationReceipt::Accepted | ClaudeOperationReceipt::Rejected
            ),
            "invalid final Claude operation outcome"
        );
        let value = if outcome == ClaudeOperationReceipt::Accepted {
            "accepted"
        } else {
            "rejected"
        };
        let connection = open_connection(&self.0)?;
        let changed = connection.execute(
            "UPDATE claude_operations SET outcome=?5
             WHERE session=?1 AND operation=?2 AND kind=?3 AND fingerprint=?4 AND outcome='unknown'",
            params![session.to_string(), operation.to_string(), kind, &fingerprint[..], value],
        )?;
        ensure!(
            changed == 1,
            "Claude operation receipt missing or already resolved"
        );
        Ok(())
    }

    pub fn async_question_skips(
        &self,
        owner: &CodexOwnerIdentity,
        request_id: &str,
    ) -> Result<HashSet<String>> {
        let (home_digest, thread) = async_question_scope(owner, request_id)?;
        let connection = open_connection(&self.0)?;
        let mut statement = connection.prepare(
            "SELECT question FROM async_question_skips
             WHERE host='local' AND codex_home=?1 AND thread=?2 AND request=?3",
        )?;
        let questions = statement
            .query_map(params![&home_digest[..], thread, request_id], |row| {
                row.get(0)
            })?
            .collect::<rusqlite::Result<HashSet<String>>>()?;
        Ok(questions)
    }

    pub fn skip_async_question(
        &self,
        owner: &CodexOwnerIdentity,
        request_id: &str,
        question_id: &str,
    ) -> Result<()> {
        let (home_digest, thread) = async_question_scope(owner, request_id)?;
        validate_async_question_key(question_id, "question identity")?;
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO async_question_skips(host,codex_home,thread,request,question)
             VALUES('local',?1,?2,?3,?4) ON CONFLICT DO NOTHING",
            params![&home_digest[..], thread, request_id, question_id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn reserve_creation(
        &self,
        request_id: Uuid,
        intent_fingerprint: [u8; 32],
        runtime_fingerprint: [u8; 32],
    ) -> Result<CreationReservation> {
        self.reserve_child(request_id, intent_fingerprint, runtime_fingerprint, false)
    }

    /// An accepted edit removes its original row. Resolve an exact replay by
    /// the intent (which includes the owner, login, original key and version)
    /// without requiring a fresh lookup of the now absent source.
    pub fn prior_edit(
        &self,
        request: Uuid,
        intent: [u8; 32],
    ) -> Result<Option<CreationReservation>> {
        let connection = open_connection(&self.0)?;
        let Some(row) = creation_row(&connection, request)? else {
            return Ok(None);
        };
        ensure!(
            row.intent_fingerprint.as_slice() == intent,
            "edit request identity changed"
        );
        creation_reservation(&row).map(Some)
    }

    /// Native fork may have stored a child before failing to attach it. A new
    /// browser request id cannot supersede an unresolved cut of the same source.
    pub fn reserve_fork(
        &self,
        request_id: Uuid,
        intent_fingerprint: [u8; 32],
        source_cut: [u8; 32],
    ) -> Result<CreationReservation> {
        self.reserve_child(request_id, intent_fingerprint, source_cut, true)
    }

    fn reserve_child(
        &self,
        request_id: Uuid,
        intent_fingerprint: [u8; 32],
        runtime_fingerprint: [u8; 32],
        fork: bool,
    ) -> Result<CreationReservation> {
        ensure!(!request_id.is_nil(), "invalid creation request identity");
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(row) = creation_row(&transaction, request_id)? {
            verify_creation_binding(&row, &intent_fingerprint, &runtime_fingerprint)?;
            return creation_reservation(&row);
        }
        if fork && transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM creation_receipts WHERE runtime_fingerprint=?1 AND state='pending')",
            [runtime_fingerprint], |row| row.get::<_, bool>(0),
        )? {
            return Ok(CreationReservation::Unknown);
        }
        transaction.execute(
            "INSERT INTO creation_receipts
             (request,intent_fingerprint,runtime_fingerprint,state,thread_id)
             VALUES (?1,?2,?3,'pending',NULL)",
            params![
                request_id.to_string(),
                &intent_fingerprint[..],
                &runtime_fingerprint[..]
            ],
        )?;
        transaction.commit()?;
        Ok(CreationReservation::Reserved)
    }

    pub fn record_created(
        &self,
        request_id: Uuid,
        intent_fingerprint: [u8; 32],
        runtime_fingerprint: [u8; 32],
        thread_id: Uuid,
    ) -> Result<()> {
        ensure!(!request_id.is_nil(), "invalid creation request identity");
        ensure!(!thread_id.is_nil(), "invalid created thread identity");
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = creation_row(&transaction, request_id)?
            .ok_or_else(|| anyhow::anyhow!("creation reservation is missing"))?;
        verify_creation_binding(&row, &intent_fingerprint, &runtime_fingerprint)?;
        match (row.state.as_str(), row.thread_id.as_deref()) {
            ("pending", None) => {
                let changed = transaction.execute(
                    "UPDATE creation_receipts SET state='created',thread_id=?2
                     WHERE request=?1 AND state='pending' AND thread_id IS NULL",
                    params![request_id.to_string(), thread_id.to_string()],
                )?;
                ensure!(changed == 1, "creation reservation changed concurrently");
            }
            ("created" | "complete", Some(existing)) => {
                ensure!(
                    existing == thread_id.to_string(),
                    "creation request already refers to another thread"
                );
            }
            _ => anyhow::bail!("invalid saved creation receipt"),
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn mark_complete(
        &self,
        request_id: Uuid,
        intent_fingerprint: [u8; 32],
        runtime_fingerprint: [u8; 32],
        thread_id: Uuid,
    ) -> Result<()> {
        ensure!(!request_id.is_nil(), "invalid creation request identity");
        ensure!(!thread_id.is_nil(), "invalid created thread identity");
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = creation_row(&transaction, request_id)?
            .ok_or_else(|| anyhow::anyhow!("creation reservation is missing"))?;
        verify_creation_binding(&row, &intent_fingerprint, &runtime_fingerprint)?;
        match (row.state.as_str(), row.thread_id.as_deref()) {
            ("created", Some(existing)) if existing == thread_id.to_string() => {
                let changed = transaction.execute(
                    "UPDATE creation_receipts SET state='complete'
                     WHERE request=?1 AND state='created' AND thread_id=?2",
                    params![request_id.to_string(), thread_id.to_string()],
                )?;
                ensure!(changed == 1, "created receipt changed concurrently");
            }
            ("complete", Some(existing)) => ensure!(
                existing == thread_id.to_string(),
                "creation request already refers to another thread"
            ),
            ("pending", None) => anyhow::bail!("thread creation has not been recorded"),
            _ => anyhow::bail!("created thread identity changed"),
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn release_pending(
        &self,
        request_id: Uuid,
        intent_fingerprint: [u8; 32],
        runtime_fingerprint: [u8; 32],
        failure: &DispatchFailure,
    ) -> Result<()> {
        ensure!(!request_id.is_nil(), "invalid creation request identity");
        ensure!(
            matches!(failure, DispatchFailure::NotSent(_)),
            "creation reservation can only be released when no side effect was sent"
        );
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = creation_row(&transaction, request_id)?
            .ok_or_else(|| anyhow::anyhow!("creation reservation is missing"))?;
        verify_creation_binding(&row, &intent_fingerprint, &runtime_fingerprint)?;
        ensure!(
            row.state == "pending" && row.thread_id.is_none(),
            "only an unresolved creation reservation can be released"
        );
        let changed = transaction.execute(
            "DELETE FROM creation_receipts WHERE request=?1 AND state='pending' AND thread_id IS NULL",
            [request_id.to_string()],
        )?;
        ensure!(changed == 1, "creation reservation changed concurrently");
        transaction.commit()?;
        Ok(())
    }

    pub fn can_continue_task(&self, thread: Uuid, turn: &str) -> Result<bool> {
        let connection = open_connection(&self.0)?;
        continuation_available(&connection, thread, &Sha256::digest(turn))
    }

    /// A missing local process cannot establish the result of a previous write.
    pub fn has_pending_codex_writes(&self) -> Result<bool> {
        let connection = open_connection(&self.0)?;
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE host='local' AND outcome NOT IN ('accepted','rejected'))
                 OR EXISTS(SELECT 1 FROM resume_attempts WHERE host='local' AND state!='joined')
                 OR EXISTS(SELECT 1 FROM creation_receipts WHERE state!='complete')
                 OR EXISTS(SELECT 1 FROM codex_desktop_launches WHERE state='unknown')",
            [],
            |row| row.get(0),
        )?)
    }

    /// An unconnected Desktop may own remote work. Its normal quit cannot use
    /// the narrower local-account scope to overlook an unresolved remote write.
    pub fn has_pending_codex_desktop_quit(&self) -> Result<bool> {
        let connection = open_connection(&self.0)?;
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE outcome NOT IN ('accepted','rejected'))
                 OR EXISTS(SELECT 1 FROM resume_attempts WHERE state!='joined')
                 OR EXISTS(SELECT 1 FROM creation_receipts WHERE state!='complete')
                 OR EXISTS(SELECT 1 FROM codex_desktop_launches WHERE state='unknown')",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn reserve_resume(&self, thread: Uuid) -> Result<bool> {
        ensure!(!thread.is_nil(), "invalid resume identity");
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state = transaction
            .query_row(
                "SELECT state FROM resume_attempts WHERE host='local' AND thread=?1",
                [thread.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        match state.as_deref() {
            None => {
                transaction.execute(
                    "INSERT INTO resume_attempts(host,thread,state) VALUES('local',?1,'unknown')",
                    [thread.to_string()],
                )?;
                transaction.commit()?;
                Ok(true)
            }
            Some("unknown") => {
                transaction.commit()?;
                Ok(false)
            }
            Some("joined") => {
                transaction.execute(
                    "UPDATE resume_attempts SET state='unknown' WHERE host='local' AND thread=?1",
                    [thread.to_string()],
                )?;
                transaction.commit()?;
                Ok(true)
            }
            Some(_) => anyhow::bail!("invalid saved resume state"),
        }
    }

    pub fn finish_resume(&self, thread: Uuid, joined: bool) -> Result<()> {
        let connection = open_connection(&self.0)?;
        let changed = if joined {
            connection.execute(
                "UPDATE resume_attempts SET state='joined' WHERE host='local' AND thread=?1 AND state='unknown'",
                [thread.to_string()],
            )?
        } else {
            connection.execute(
                "DELETE FROM resume_attempts WHERE host='local' AND thread=?1 AND state='unknown'",
                [thread.to_string()],
            )?
        };
        ensure!(changed == 1, "resume receipt missing or already resolved");
        Ok(())
    }
}

fn creation_row(connection: &Connection, request_id: Uuid) -> Result<Option<CreationRow>> {
    Ok(connection
        .query_row(
            "SELECT intent_fingerprint,runtime_fingerprint,state,thread_id
             FROM creation_receipts WHERE request=?1",
            [request_id.to_string()],
            |row| {
                Ok(CreationRow {
                    intent_fingerprint: row.get(0)?,
                    runtime_fingerprint: row.get(1)?,
                    state: row.get(2)?,
                    thread_id: row.get(3)?,
                })
            },
        )
        .optional()?)
}

fn verify_creation_binding(
    row: &CreationRow,
    intent_fingerprint: &[u8; 32],
    runtime_fingerprint: &[u8; 32],
) -> Result<()> {
    ensure!(
        row.intent_fingerprint.as_slice() == &intent_fingerprint[..],
        "creation request ID reused with different intent"
    );
    ensure!(
        row.runtime_fingerprint.as_slice() == &runtime_fingerprint[..],
        "creation request runtime changed"
    );
    Ok(())
}

fn creation_reservation(row: &CreationRow) -> Result<CreationReservation> {
    match (row.state.as_str(), row.thread_id.as_deref()) {
        ("pending", None) => Ok(CreationReservation::Unknown),
        ("created", Some(thread)) => Ok(CreationReservation::Created {
            thread_id: Uuid::parse_str(thread)?,
            complete: false,
        }),
        ("complete", Some(thread)) => Ok(CreationReservation::Created {
            thread_id: Uuid::parse_str(thread)?,
            complete: true,
        }),
        _ => anyhow::bail!("invalid saved creation receipt"),
    }
}

pub(super) fn open_connection(path: &Path) -> Result<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    Ok(connection)
}

fn owner_fingerprint(owner: &CodexOwnerIdentity) -> Result<[u8; 32]> {
    owner.validate()?;
    let serialized = serde_json::to_vec(owner)?;
    Ok(Sha256::digest(serialized).into())
}

fn async_question_scope(
    owner: &CodexOwnerIdentity,
    request_id: &str,
) -> Result<([u8; 32], String)> {
    owner.validate()?;
    validate_async_question_key(request_id, "request identity")?;
    let home = owner.runtime.codex_home.as_str().as_bytes();
    Ok((
        Sha256::digest(home).into(),
        owner.thread.thread_id.to_string(),
    ))
}

fn validate_async_question_key(value: &str, label: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control),
        "invalid async question {label}"
    );
    Ok(())
}

fn request_fingerprint(owner: &CodexOwnerIdentity, operation: &Operation) -> Result<[u8; 32]> {
    let serialized = serde_json::to_vec(&(owner, operation))?;
    Ok(Sha256::digest(serialized).into())
}

// The source turn remains consumed across process and proxy generations. The
// owner fingerprint is checked separately before returning a prior receipt.
fn continuation_available(connection: &Connection, thread: Uuid, target: &[u8]) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM receipts WHERE host='local' AND thread=?1 AND
         (continuation_target=?2 OR (outcome NOT IN ('accepted','rejected') AND
          (operation_kind IS NULL OR operation_kind IN ('send','continueTask','goal','answerAsyncQuestion')))))",
        params![thread.to_string(), target],
        |row| row.get(0),
    )?)
}

fn operation_kind(operation: &Operation) -> &'static str {
    match operation {
        Operation::Rename { .. } => "rename",
        Operation::Compact => "compact",
        Operation::Archive { .. } => "archive",
        Operation::Organization { .. } => "organization",
        Operation::Delete { .. } => "delete",
        Operation::Send { .. } => "send",
        Operation::ContinueTask { .. } => "continueTask",
        Operation::Goal { .. } => "goal",
        Operation::AnswerAsyncQuestion { .. } => "answerAsyncQuestion",
        Operation::Stop { .. } => "stop",
    }
}

impl Receipts for Journal {
    fn reserve(
        &self,
        owner: &CodexOwnerIdentity,
        id: Uuid,
        operation: &Operation,
    ) -> Result<Option<Delivery>> {
        let owner_digest = owner_fingerprint(owner)?;
        let request_digest = request_fingerprint(owner, operation)?;
        let kind = operation_kind(operation);
        let thread = owner.thread.thread_id;
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target = match operation {
            Operation::ContinueTask { turn } => Some(Sha256::digest(turn)),
            _ => None,
        };
        let target = target.as_ref().map(|digest| &digest[..]);
        let available = match target {
            Some(target) => continuation_available(&transaction, thread, target)?,
            None => true,
        };
        if available {
            let inserted = transaction.execute(
                "INSERT INTO receipts (host,thread,submission,fingerprint,outcome,owner_fingerprint,operation_kind,continuation_target)
                 VALUES ('local',?1,?2,?3,'unknown',?4,?5,?6) ON CONFLICT DO NOTHING",
                params![thread.to_string(), id.to_string(), &request_digest[..], &owner_digest[..], kind, target],
            )?;
            if inserted == 1 {
                transaction.commit()?;
                return Ok(None);
            }
        }
        // A conflicting submission ID takes precedence over a turn match.
        let previous = transaction
            .query_row(
                "SELECT fingerprint,owner_fingerprint,operation_kind,outcome FROM receipts
             WHERE host='local' AND thread=?1 AND (submission=?2 OR continuation_target=?3)
             ORDER BY submission=?2 DESC LIMIT 1",
                params![thread.to_string(), id.to_string(), target],
                |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, Option<Vec<u8>>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((previous_request, previous_owner, previous_kind, outcome)) = previous else {
            anyhow::bail!("a Codex submission is still pending");
        };
        transaction.commit()?;
        let Some(previous_owner) = previous_owner else {
            return Ok(Some(Delivery::Unknown));
        };
        ensure!(previous_owner == owner_digest, "submission owner changed");
        ensure!(
            previous_request == request_digest,
            "submission id reused with different content"
        );
        ensure!(
            previous_kind
                .as_deref()
                .is_none_or(|previous| previous == kind),
            "submission id reused for a different operation"
        );
        Ok(Some(match outcome.as_str() {
            "accepted" => Delivery::Accepted,
            "rejected" => Delivery::Rejected,
            _ => Delivery::Unknown,
        }))
    }

    fn finish(&self, owner: &CodexOwnerIdentity, id: Uuid, outcome: Delivery) -> Result<()> {
        let owner_digest = owner_fingerprint(owner)?;
        let connection = open_connection(&self.0)?;
        let value = match outcome {
            Delivery::Accepted => "accepted",
            Delivery::Rejected => "rejected",
            Delivery::Unknown => {
                let matching = connection
                    .query_row(
                        "SELECT 1 FROM receipts WHERE host=?1 AND thread=?2 AND submission=?3
                         AND owner_fingerprint=?4",
                        params![
                            "local",
                            owner.thread.thread_id.to_string(),
                            id.to_string(),
                            &owner_digest[..]
                        ],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                ensure!(matching, "receipt missing or owner changed");
                return Ok(());
            }
        };
        let changed = connection.execute(
            "UPDATE receipts SET outcome=?5 WHERE host=?1 AND thread=?2 AND submission=?3
             AND owner_fingerprint=?4 AND outcome='unknown'",
            params![
                "local",
                owner.thread.thread_id.to_string(),
                id.to_string(),
                &owner_digest[..],
                value
            ],
        )?;
        ensure!(changed == 1, "receipt missing or already resolved");
        Ok(())
    }
}

impl Journal {
    pub fn unknown_deletions(&self, owner: &CodexOwnerIdentity) -> Result<Vec<Uuid>> {
        let owner_digest = owner_fingerprint(owner)?;
        let connection = open_connection(&self.0)?;
        let mut statement = connection.prepare(
            "SELECT submission FROM receipts
             WHERE host='local' AND thread=?1 AND owner_fingerprint=?2
               AND operation_kind='delete' AND outcome='unknown'
             ORDER BY submission",
        )?;
        let rows = statement.query_map(
            params![owner.thread.thread_id.to_string(), &owner_digest[..]],
            |row| row.get::<_, String>(0),
        )?;
        rows.map(|row| {
            Uuid::parse_str(&row?)
                .map_err(|error| anyhow::anyhow!("invalid deletion receipt: {error}"))
        })
        .collect()
    }

    pub fn confirm_deletion_retries(&self, owner: &CodexOwnerIdentity, ids: &[Uuid]) -> Result<()> {
        ensure!(!ids.is_empty(), "deletion retry list is empty");
        ensure!(
            ids.iter().all(|id| !id.is_nil())
                && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
            "deletion retry list contains an invalid or repeated request"
        );
        let owner_digest = owner_fingerprint(owner)?;
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pending = {
            let mut statement = transaction.prepare(
                "SELECT submission FROM receipts
                 WHERE host='local' AND thread=?1 AND owner_fingerprint=?2
                   AND operation_kind='delete' AND outcome='unknown'",
            )?;
            statement
                .query_map(
                    params![owner.thread.thread_id.to_string(), &owner_digest[..]],
                    |row| row.get::<_, String>(0),
                )?
                .collect::<rusqlite::Result<HashSet<_>>>()?
        };
        let requested = ids.iter().map(Uuid::to_string).collect::<HashSet<_>>();
        ensure!(
            pending == requested,
            "deletion retry set changed before confirmation"
        );
        for id in ids {
            let changed = transaction.execute(
                "UPDATE receipts SET outcome='accepted'
                 WHERE host='local' AND thread=?1 AND submission=?2
                   AND owner_fingerprint=?3 AND operation_kind='delete' AND outcome='unknown'",
                params![
                    owner.thread.thread_id.to_string(),
                    id.to_string(),
                    &owner_digest[..]
                ],
            )?;
            ensure!(
                changed == 1,
                "deletion retry receipt changed before confirmation"
            );
        }
        transaction.commit()?;
        Ok(())
    }

    /// Read a submission outcome without reserving or changing its receipt.
    /// The owner fingerprint keeps this lookup scoped to the live native
    /// session that originally accepted the request.
    pub fn status(&self, owner: &CodexOwnerIdentity, id: Uuid) -> Result<Option<Delivery>> {
        let owner_digest = owner_fingerprint(owner)?;
        let connection = open_connection(&self.0)?;
        let outcome = connection
            .query_row(
                "SELECT outcome FROM receipts
                 WHERE host=?1 AND thread=?2 AND submission=?3 AND owner_fingerprint=?4",
                params![
                    "local",
                    owner.thread.thread_id.to_string(),
                    id.to_string(),
                    &owner_digest[..]
                ],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        outcome
            .map(|value| match value.as_str() {
                "accepted" => Ok(Delivery::Accepted),
                "rejected" => Ok(Delivery::Rejected),
                "unknown" => Ok(Delivery::Unknown),
                _ => Err(anyhow::anyhow!("invalid saved delivery receipt")),
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::{
        CanonicalPath, DaemonProcessIdentity, PathFlavor, RuntimeOwnerIdentity,
        RuntimeSocketIdentity, Source, ThreadProvenance,
    };
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    fn owner() -> CodexOwnerIdentity {
        let path = |value: &str| CanonicalPath::new(value, PathFlavor::Posix).unwrap();
        let executable = path("/home/fixture/.codex/codex");
        CodexOwnerIdentity {
            thread: ThreadProvenance {
                thread_id: Uuid::new_v4(),
                source: Source::Cli,
                provider: "test".into(),
                cwd: path("/project"),
            },
            runtime: RuntimeOwnerIdentity {
                codex_home: path("/home/fixture/.codex"),
                selected_executable: executable.clone(),
                selected_version: "1.0.0".into(),
                daemon: DaemonProcessIdentity {
                    pid: 1234,
                    creation_token: "fixture".into(),
                    image: executable,
                    user_identity: "S-1-5-21-fixture".into(),
                },
                socket: RuntimeSocketIdentity {
                    path: path("/home/fixture/.codex/app-server-control/app-server-control.sock"),
                    peer_pid: 1234,
                }
                .into(),
            },
            proxy_generation: 1,
        }
    }

    fn send() -> Operation {
        Operation::Send {
            text: "hello".into(),
            work_mode: None,
            skills: vec![],
            references: vec![],
            attachments: vec![],
        }
    }

    fn owner_at(codex_home: &str, thread_id: Uuid) -> CodexOwnerIdentity {
        let path = |value: &str| CanonicalPath::new(value, PathFlavor::Posix).unwrap();
        let executable = path(&format!("{codex_home}/codex"));
        CodexOwnerIdentity {
            thread: ThreadProvenance {
                thread_id,
                source: Source::Cli,
                provider: "test".into(),
                cwd: path("/project"),
            },
            runtime: RuntimeOwnerIdentity {
                codex_home: path(codex_home),
                selected_executable: executable.clone(),
                selected_version: "1.0.0".into(),
                daemon: DaemonProcessIdentity {
                    pid: 1234,
                    creation_token: "fixture".into(),
                    image: executable,
                    user_identity: "S-1-5-21-fixture".into(),
                },
                socket: RuntimeSocketIdentity {
                    path: path(&format!(
                        "{codex_home}/app-server-control/app-server-control.sock"
                    )),
                    peer_pid: 1234,
                }
                .into(),
            },
            proxy_generation: 1,
        }
    }

    #[test]
    fn async_question_skips_persist_and_are_scoped_by_home_thread_and_request() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let thread = Uuid::new_v4();
        let owner = owner_at("/home/one/.codex", thread);
        let request = "async:turn:message";
        let journal = Journal::open(&dir)?;

        journal.skip_async_question(&owner, request, "question-one")?;
        journal.skip_async_question(&owner, request, "question-one")?;
        assert_eq!(
            journal.async_question_skips(&owner, request)?,
            HashSet::from(["question-one".to_string()])
        );
        journal.skip_async_question(&owner, request, "question-two")?;
        drop(journal);

        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.async_question_skips(&owner, request)?,
            HashSet::from(["question-one".to_string(), "question-two".to_string()])
        );
        assert!(
            journal
                .async_question_skips(&owner, "async:turn:other")?
                .is_empty()
        );
        assert!(
            journal
                .async_question_skips(&owner_at("/home/one/.codex", Uuid::new_v4()), request)?
                .is_empty()
        );
        assert!(
            journal
                .async_question_skips(&owner_at("/home/two/.codex", thread), request)?
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn async_question_skip_rejects_invalid_keys() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let owner = owner_at("/home/one/.codex", Uuid::new_v4());
        let journal = Journal::open(&dir)?;

        assert!(journal.async_question_skips(&owner, "\n").is_err());
        assert!(
            journal
                .skip_async_question(&owner, "request", "\n")
                .is_err()
        );
        assert!(
            journal
                .skip_async_question(&owner, &"x".repeat(1025), "question")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn uncertain_resume_is_quarantined_across_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let thread = owner().thread.thread_id;

        assert!(journal.reserve_resume(thread)?);
        assert!(!journal.reserve_resume(thread)?);
        drop(journal);

        let journal = Journal::open(&dir)?;
        assert!(!journal.reserve_resume(thread)?);
        journal.finish_resume(thread, false)?;
        assert!(journal.reserve_resume(thread)?);
        journal.finish_resume(thread, true)?;
        assert!(journal.reserve_resume(thread)?);
        Ok(())
    }

    #[test]
    fn task_continuation_is_bound_to_the_original_turn_across_restarts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let mut owner = owner();
        let thread = owner.thread.thread_id;
        let operation = Operation::ContinueTask {
            turn: "original".into(),
        };
        let next = Operation::ContinueTask {
            turn: "next".into(),
        };
        let send_id = Uuid::new_v4();
        let id = Uuid::new_v4();
        assert_eq!(journal.reserve(&owner, send_id, &send())?, None);
        assert!(!journal.can_continue_task(thread, "original")?);
        assert!(journal.reserve(&owner, id, &operation).is_err());
        journal.finish(&owner, send_id, Delivery::Accepted)?;
        assert!(journal.can_continue_task(thread, "original")?);
        assert!(journal.reserve(&owner, send_id, &operation).is_err());
        assert_eq!(journal.reserve(&owner, id, &operation)?, None);
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve(&owner, Uuid::new_v4(), &operation)?,
            Some(Delivery::Unknown)
        );
        assert!(!journal.can_continue_task(thread, "next")?);
        journal.finish(&owner, id, Delivery::Accepted)?;
        assert_eq!(
            journal.reserve(&owner, id, &operation)?,
            Some(Delivery::Accepted)
        );
        assert_eq!(
            journal.reserve(&owner, Uuid::new_v4(), &operation)?,
            Some(Delivery::Accepted)
        );
        assert!(!journal.can_continue_task(thread, "original")?);
        assert!(journal.can_continue_task(thread, "next")?);
        assert!(journal.reserve(&owner, id, &next).is_err());
        assert!(journal.reserve(&owner, send_id, &operation).is_err());
        owner.proxy_generation += 1;
        assert!(journal.reserve(&owner, Uuid::new_v4(), &operation).is_err());
        assert_eq!(journal.reserve(&owner, Uuid::new_v4(), &next)?, None);
        Ok(())
    }

    #[test]
    fn pending_survives_restart_and_terminal_outcomes_are_final() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let owner = owner();
        let id = Uuid::new_v4();
        let send = send();
        assert_eq!(Journal::open(&dir)?.reserve(&owner, id, &send)?, None);
        let journal = Journal::open(&dir)?;
        assert_eq!(journal.reserve(&owner, id, &send)?, Some(Delivery::Unknown));
        assert!(
            journal
                .reserve(
                    &owner,
                    id,
                    &Operation::Stop {
                        turn: "turn".into()
                    }
                )
                .is_err()
        );
        journal.finish(&owner, id, Delivery::Accepted)?;
        assert!(journal.finish(&owner, id, Delivery::Rejected).is_err());
        assert_eq!(
            journal.reserve(&owner, id, &send)?,
            Some(Delivery::Accepted)
        );
        Ok(())
    }

    #[test]
    fn deletion_retry_confirmation_requires_the_exact_owner_bound_unknown_set() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let owner = owner();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let operation = Operation::Delete {
            scope: vec![owner.thread.thread_id],
        };

        assert_eq!(journal.reserve(&owner, first, &operation)?, None);
        let previewed = journal.unknown_deletions(&owner)?;
        assert_eq!(previewed, vec![first]);
        assert_eq!(journal.reserve(&owner, second, &operation)?, None);
        assert!(
            journal
                .confirm_deletion_retries(&owner, &previewed)
                .is_err()
        );
        assert!(
            journal
                .confirm_deletion_retries(&owner, &[first, first])
                .is_err()
        );

        let mut changed_owner = owner.clone();
        changed_owner.proxy_generation += 1;
        assert!(
            journal
                .confirm_deletion_retries(&changed_owner, &[first, second])
                .is_err()
        );
        assert!(journal.unknown_deletions(&changed_owner)?.is_empty());

        let current = Uuid::new_v4();
        assert_eq!(journal.reserve(&owner, current, &operation)?, None);
        journal.finish(&owner, current, Delivery::Accepted)?;
        let mut pending = journal.unknown_deletions(&owner)?;
        pending.sort_unstable();
        let mut exact = vec![first, second];
        exact.sort_unstable();
        assert_eq!(pending, exact);
        journal.confirm_deletion_retries(&owner, &pending)?;
        assert!(journal.unknown_deletions(&owner)?.is_empty());
        Ok(())
    }

    #[test]
    fn status_is_read_only_and_owner_scoped() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let owner = owner();
        let id = Uuid::new_v4();
        assert_eq!(journal.status(&owner, id)?, None);
        assert_eq!(journal.reserve(&owner, id, &send())?, None);
        assert_eq!(journal.status(&owner, id)?, Some(Delivery::Unknown));
        journal.finish(&owner, id, Delivery::Accepted)?;
        assert_eq!(journal.status(&owner, id)?, Some(Delivery::Accepted));

        let mut changed = owner.clone();
        changed.proxy_generation += 1;
        assert!(journal.status(&changed, id)?.is_none());
        assert_eq!(journal.status(&owner, id)?, Some(Delivery::Accepted));
        Ok(())
    }

    #[test]
    fn desktop_quit_keeps_unresolved_remote_work_across_reopen() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = crate::Directory::open(root.path().join("profile"))?;
        let journal = Journal::open(&directory)?;
        assert!(!journal.has_pending_codex_desktop_quit()?);
        let connection = open_connection(&journal.0)?;
        connection.execute("INSERT INTO receipts(host,thread,submission,fingerprint,outcome) VALUES ('remote:fixture','thread','request',?1,'unknown')", [[0u8;32]])?;
        assert!(!journal.has_pending_codex_writes()?);
        assert!(journal.has_pending_codex_desktop_quit()?);
        drop(journal);
        let journal = Journal::open(&directory)?;
        assert!(journal.has_pending_codex_desktop_quit()?);
        connection.execute("UPDATE receipts SET outcome='accepted'", [])?;
        assert!(!journal.has_pending_codex_desktop_quit()?);
        connection.execute("INSERT INTO resume_attempts(host,thread,state) VALUES ('remote:fixture','thread','unknown')", [])?;
        assert!(!journal.has_pending_codex_writes()?);
        assert!(journal.has_pending_codex_desktop_quit()?);
        connection.execute("UPDATE resume_attempts SET state='joined'", [])?;
        assert!(!journal.has_pending_codex_desktop_quit()?);
        Ok(())
    }

    #[test]
    fn unknown_rename_receipt_stays_quarantined_and_bound_to_title() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let owner = owner();
        let id = Uuid::new_v4();
        let operation = Operation::Rename {
            title: "release notes".into(),
        };
        let journal = Journal::open(&dir)?;

        assert_eq!(journal.reserve(&owner, id, &operation)?, None);
        assert_eq!(
            journal.reserve(&owner, id, &operation)?,
            Some(Delivery::Unknown)
        );
        assert!(
            journal
                .reserve(
                    &owner,
                    id,
                    &Operation::Rename {
                        title: "different title".into()
                    }
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn reservation_and_finish_are_bound_to_runtime_and_generation() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let owner = owner();
        let id = Uuid::new_v4();
        let operation = send();

        assert_eq!(journal.reserve(&owner, id, &operation)?, None);

        let mut changed_generation = owner.clone();
        changed_generation.proxy_generation += 1;
        assert!(
            journal
                .reserve(&changed_generation, id, &operation)
                .is_err()
        );
        assert!(
            journal
                .finish(&changed_generation, id, Delivery::Accepted)
                .is_err()
        );
        assert!(
            journal
                .finish(&changed_generation, id, Delivery::Unknown)
                .is_err()
        );

        let mut changed_runtime = owner.clone();
        changed_runtime.runtime.daemon.creation_token = "another-runtime".into();
        assert!(journal.reserve(&changed_runtime, id, &operation).is_err());
        assert!(
            journal
                .finish(&changed_runtime, id, Delivery::Accepted)
                .is_err()
        );

        assert_eq!(
            journal.reserve(&owner, id, &operation)?,
            Some(Delivery::Unknown)
        );
        journal.finish(&owner, id, Delivery::Accepted)?;
        assert_eq!(
            journal.reserve(&owner, id, &operation)?,
            Some(Delivery::Accepted)
        );
        Ok(())
    }

    #[test]
    fn work_modes_and_goal_changes_cannot_reuse_a_receipt_after_restart() -> Result<()> {
        use bridge_domain::codex_modes::{CollaborationMode, GoalChange};
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let owner = owner();
        let journal = Journal::open(&dir)?;
        let send = |work_mode| Operation::Send {
            text: "request".into(),
            work_mode,
            skills: vec![],
            references: vec![],
            attachments: vec![],
        };
        let id = Uuid::new_v4();
        let plan = send(Some(CollaborationMode::Plan));
        assert_eq!(journal.reserve(&owner, id, &plan)?, None);
        let create = Operation::Goal {
            change: GoalChange::Create {
                objective: "request".into(),
            },
        };
        let goal_id = Uuid::new_v4();
        assert_eq!(journal.reserve(&owner, goal_id, &create)?, None);
        drop(journal);
        let journal = Journal::open(&dir)?;
        assert_eq!(journal.reserve(&owner, id, &plan)?, Some(Delivery::Unknown));
        assert!(
            journal
                .reserve(&owner, id, &send(Some(CollaborationMode::Default)))
                .is_err()
        );
        assert!(journal.reserve(&owner, id, &create).is_err());
        assert_eq!(
            journal.reserve(&owner, goal_id, &create)?,
            Some(Delivery::Unknown)
        );
        assert!(journal.reserve(&owner, goal_id, &send(None)).is_err());
        Ok(())
    }

    #[test]
    fn send_receipt_fingerprint_includes_selected_skills() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let owner = owner();
        let id = Uuid::new_v4();
        let first = Operation::Send {
            text: "same prompt".into(),
            work_mode: None,
            skills: vec!["skill-a".into()],
            references: vec![],
            attachments: vec![],
        };
        assert_eq!(journal.reserve(&owner, id, &first)?, None);
        assert!(
            journal
                .reserve(
                    &owner,
                    id,
                    &Operation::Send {
                        text: "same prompt".into(),
                        work_mode: None,
                        skills: vec!["skill-b".into()],
                        references: vec![],
                        attachments: vec![],
                    },
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn send_receipt_fingerprint_includes_project_references() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        let owner = owner();
        let id = Uuid::new_v4();
        let operation = Operation::Send {
            text: "inspect".into(),
            work_mode: None,
            skills: vec![],
            references: vec![bridge_domain::WorkspaceReference {
                name: "brief.txt".into(),
                path: "/work/project/brief.txt".into(),
                kind: "file".into(),
                size: Some(5),
                image: None,
            }],
            attachments: vec![],
        };
        assert_eq!(journal.reserve(&owner, id, &operation)?, None);
        assert!(
            journal
                .reserve(
                    &owner,
                    id,
                    &Operation::Send {
                        text: "inspect".into(),
                        work_mode: None,
                        skills: vec![],
                        references: vec![bridge_domain::WorkspaceReference {
                            name: "other.txt".into(),
                            path: "/work/project/other.txt".into(),
                            kind: "file".into(),
                            size: Some(5),
                            image: None,
                        }],
                        attachments: vec![],
                    },
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn migrates_preview_rows_without_rebinding_or_dropping_them() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let owner = owner();
        let id = Uuid::new_v4();
        let operation = send();
        let path = dir.root().join("receipts.sqlite");
        open_connection(&path)?.execute_batch(
            "CREATE TABLE receipts (
                host TEXT NOT NULL, thread TEXT NOT NULL, submission TEXT NOT NULL,
                fingerprint BLOB NOT NULL, outcome TEXT NOT NULL,
                PRIMARY KEY(host, thread, submission))",
        )?;
        open_connection(&path)?.execute(
            "INSERT INTO receipts (host,thread,submission,fingerprint,outcome)
             VALUES (?1,?2,?3,?4,'accepted')",
            params![
                "local",
                owner.thread.thread_id.to_string(),
                id.to_string(),
                &[7u8; 32][..],
            ],
        )?;

        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve(&owner, id, &operation)?,
            Some(Delivery::Unknown)
        );
        assert!(journal.finish(&owner, id, Delivery::Accepted).is_err());
        assert_eq!(
            journal.reserve(
                &owner,
                id,
                &Operation::Send {
                    text: "different".into(),
                    work_mode: None,
                    skills: vec![],
                    references: vec![],
                    attachments: vec![],
                }
            )?,
            Some(Delivery::Unknown)
        );

        let connection = open_connection(&path)?;
        let (rows, outcome, owner_digest): (i64, String, Option<Vec<u8>>) = connection.query_row(
            "SELECT COUNT(*),MAX(outcome),MAX(owner_fingerprint) FROM receipts",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(rows, 1);
        assert_eq!(outcome, "accepted");
        assert_eq!(owner_digest, None);
        Ok(())
    }

    #[test]
    fn concurrent_duplicate_reservations_have_one_dispatch_winner() -> Result<()> {
        let id = Uuid::new_v4();
        assert_single_dispatch(send(), || id)
    }

    #[test]
    fn concurrent_continuations_with_different_ids_have_one_dispatch_winner() -> Result<()> {
        assert_single_dispatch(
            Operation::ContinueTask {
                turn: "interrupted".into(),
            },
            Uuid::new_v4,
        )
    }

    fn assert_single_dispatch(operation: Operation, next_id: impl Fn() -> Uuid) -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Arc::new(Journal::open(&dir)?);
        let owner = Arc::new(owner());
        let operation = Arc::new(operation);
        let worker_count = 12;
        let barrier = Arc::new(Barrier::new(worker_count));
        let dispatches = Arc::new(AtomicUsize::new(0));
        let mut workers = Vec::new();

        for _ in 0..worker_count {
            let id = next_id();
            let journal = journal.clone();
            let owner = owner.clone();
            let operation = operation.clone();
            let barrier = barrier.clone();
            let dispatches = dispatches.clone();
            workers.push(std::thread::spawn(move || -> Result<Option<Delivery>> {
                barrier.wait();
                let reservation = journal.reserve(&owner, id, &operation)?;
                if reservation.is_none() {
                    dispatches.fetch_add(1, Ordering::SeqCst);
                }
                Ok(reservation)
            }));
        }

        let mut dispatch_winners = 0;
        let mut duplicate_reservations = 0;
        for worker in workers {
            match worker.join().expect("reservation thread panicked")? {
                None => dispatch_winners += 1,
                Some(Delivery::Unknown) => duplicate_reservations += 1,
                Some(other) => panic!("unexpected duplicate reservation result: {other:?}"),
            }
        }
        assert_eq!(dispatch_winners, 1);
        assert_eq!(duplicate_reservations, worker_count - 1);
        assert_eq!(dispatches.load(Ordering::SeqCst), 1);
        Ok(())
    }

    fn creation_fingerprints() -> ([u8; 32], [u8; 32]) {
        ([0x31; 32], [0x72; 32])
    }

    #[test]
    fn unknown_creation_is_quarantined_across_reopen_and_bindings_are_immutable() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let request_id = Uuid::new_v4();
        let (intent, runtime) = creation_fingerprints();
        let journal = Journal::open(&dir)?;

        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Reserved
        );
        drop(journal);

        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Unknown
        );
        assert!(
            journal
                .reserve_creation(request_id, [0x32; 32], runtime)
                .is_err()
        );
        assert!(
            journal
                .reserve_creation(request_id, intent, [0x73; 32])
                .is_err()
        );
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Unknown
        );
        Ok(())
    }

    #[test]
    fn antigravity_settings_retries_cannot_replace_a_newer_or_other_account_choice() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&directory)?;
        let account = "a".repeat(64);
        let session = Uuid::new_v5(&Uuid::NAMESPACE_URL, b"session").to_string();
        let first = Uuid::new_v4();
        let low = AntigravityModel {
            model: "gem".into(),
            effort: "low".into(),
            native: "MODEL_L".into(),
        };
        let high = AntigravityModel {
            model: "gem".into(),
            effort: "high".into(),
            native: "MODEL_H".into(),
        };
        journal.save_antigravity_model(first, &account, &session, &low)?;
        assert!(
            journal
                .save_antigravity_model(first, &account, &session, &high)
                .is_err()
        );
        journal.save_antigravity_model(Uuid::new_v4(), &account, &session, &high)?;
        drop(journal);
        let journal = Journal::open(&directory)?;
        journal.save_antigravity_model(first, &account, &session, &low)?;
        assert_eq!(journal.antigravity_model(&account, &session)?, Some(high));
        assert_eq!(journal.antigravity_model(&"b".repeat(64), &session)?, None);
        Ok(())
    }

    #[test]
    fn antigravity_unknown_and_accepted_steps_are_not_replayed_across_logins_or_restart()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = crate::Directory::open(temp.path().join("profile"))?;
        let operation = Uuid::new_v4();
        let target = [1; 32];
        let intent = [2; 32];
        let journal = Journal::open(&directory)?;
        assert_eq!(
            journal.reserve_native_step(operation, target, intent)?,
            None
        );
        drop(journal);
        let journal = Journal::open(&directory)?;
        assert_eq!(
            journal.reserve_native_step(operation, target, intent)?,
            Some(false)
        );
        assert!(
            journal
                .reserve_native_step(Uuid::new_v4(), target, intent)
                .is_err()
        );
        assert!(
            journal
                .reserve_native_step(operation, [3; 32], intent)
                .is_err()
        );
        assert!(
            journal
                .reserve_native_step(operation, target, [4; 32])
                .is_err()
        );
        journal.finish_native_step(operation, target, intent)?;
        assert_eq!(
            journal.reserve_native_step(operation, target, intent)?,
            Some(true)
        );
        assert!(
            journal
                .finish_native_step(operation, target, intent)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn claude_control_migration_preserves_unknown_and_settled_operations() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let session = Uuid::new_v4();
        let send = Uuid::new_v4();
        let old = open_connection(&dir.root().join("receipts.sqlite"))?;
        old.execute_batch(
            "CREATE TABLE claude_operations (
            session TEXT NOT NULL, operation TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('resume','send','stop')),
            fingerprint BLOB NOT NULL CHECK(length(fingerprint)=32),
            outcome TEXT NOT NULL CHECK(outcome IN ('unknown','accepted','rejected')),
            PRIMARY KEY(session, operation))",
        )?;
        old.execute(
            "INSERT INTO claude_operations VALUES (?1,?2,'send',zeroblob(32),'unknown')",
            params![session.to_string(), send.to_string()],
        )?;
        drop(old);
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_claude_operation(session, send, "send", [0; 32])?,
            ClaudeOperationReceipt::Unknown
        );
        assert!(
            journal
                .reserve_claude_operation(session, send, "respond", [0; 32])
                .is_err()
        );
        let respond = Uuid::new_v4();
        assert_eq!(
            journal.reserve_claude_operation(session, respond, "respond", [1; 32])?,
            ClaudeOperationReceipt::Reserved
        );
        journal.finish_claude_operation(
            session,
            respond,
            "respond",
            [1; 32],
            ClaudeOperationReceipt::Accepted,
        )?;
        let reopened = Journal::open(&dir)?;
        let rename = Uuid::new_v4();
        assert_eq!(
            reopened.reserve_claude_operation(session, rename, "rename", [4; 32])?,
            ClaudeOperationReceipt::Reserved
        );
        let reopened = Journal::open(&dir)?;
        assert_eq!(
            reopened.reserve_claude_operation(session, rename, "rename", [4; 32])?,
            ClaudeOperationReceipt::Unknown
        );
        assert!(
            reopened
                .reserve_claude_operation(session, Uuid::new_v4(), "rename", [4; 32])
                .is_err()
        );
        reopened.finish_claude_operation(
            session,
            rename,
            "rename",
            [4; 32],
            ClaudeOperationReceipt::Accepted,
        )?;
        assert_eq!(
            reopened.reserve_claude_operation(session, rename, "rename", [4; 32])?,
            ClaudeOperationReceipt::Accepted
        );
        let settings = Uuid::new_v4();
        assert_eq!(
            reopened.reserve_claude_operation(session, settings, "settings", [3; 32])?,
            ClaudeOperationReceipt::Reserved
        );
        assert_eq!(
            Journal::open(&dir)?
                .reserve_claude_operation(session, settings, "settings", [3; 32])?,
            ClaudeOperationReceipt::Unknown
        );
        assert_eq!(
            reopened.reserve_claude_operation(session, respond, "respond", [1; 32])?,
            ClaudeOperationReceipt::Accepted
        );
        assert!(
            reopened
                .reserve_claude_operation(session, respond, "respond", [2; 32])
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn claude_archive_reconciles_only_exact_state_and_checks_unresolved_descendants() -> Result<()>
    {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let root = Uuid::new_v4();
        let child = Uuid::new_v4();
        let operation = Uuid::new_v4();
        let pending = Uuid::new_v4();
        let reserve = |op, observed| {
            Journal::open(&dir)?.reserve_claude_archive(
                root,
                op,
                [2; 32],
                observed,
                [3; 32],
                &[root, child],
            )
        };
        let journal = Journal::open(&dir)?;
        journal.reserve_claude_operation(child, pending, "send", [1; 32])?;
        assert!(reserve(operation, [0; 32]).is_err());
        journal.finish_claude_operation(
            child,
            pending,
            "send",
            [1; 32],
            ClaudeOperationReceipt::Accepted,
        )?;
        assert_eq!(
            reserve(operation, [0; 32])?,
            ClaudeOperationReceipt::Reserved
        );
        assert_eq!(
            reserve(operation, [4; 32])?,
            ClaudeOperationReceipt::Unknown
        );
        assert!(reserve(Uuid::new_v4(), [4; 32]).is_err());
        assert_eq!(
            reserve(operation, [3; 32])?,
            ClaudeOperationReceipt::Accepted
        );
        assert_eq!(
            reserve(operation, [0; 32])?,
            ClaudeOperationReceipt::Accepted
        );
        assert!(
            journal
                .reserve_claude_archive(root, operation, [5; 32], [3; 32], [0; 32], &[root])
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn claude_compaction_is_bound_to_its_intent_across_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let session = Uuid::new_v4();
        let operation = Uuid::new_v4();
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_claude_operation(session, operation, "compact", [1; 32])?,
            ClaudeOperationReceipt::Reserved
        );
        drop(journal);
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_claude_operation(session, operation, "compact", [1; 32])?,
            ClaudeOperationReceipt::Unknown
        );
        assert!(
            journal
                .reserve_claude_operation(session, Uuid::new_v4(), "compact", [1; 32])
                .is_err()
        );
        assert!(
            journal
                .reserve_claude_operation(session, operation, "compact", [2; 32])
                .is_err()
        );
        journal.finish_claude_operation(
            session,
            operation,
            "compact",
            [1; 32],
            ClaudeOperationReceipt::Accepted,
        )?;
        assert_eq!(
            journal.reserve_claude_operation(session, operation, "compact", [1; 32])?,
            ClaudeOperationReceipt::Accepted
        );
        Ok(())
    }

    #[test]
    fn claude_unknown_operation_is_quarantined_across_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let session = Uuid::new_v4();
        let operation = Uuid::new_v4();
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_claude_operation(session, operation, "send", [0x43; 32])?,
            ClaudeOperationReceipt::Reserved
        );
        drop(journal);

        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_claude_operation(session, operation, "send", [0x43; 32])?,
            ClaudeOperationReceipt::Unknown
        );
        assert!(
            journal
                .reserve_claude_operation(session, operation, "stop", [0x43; 32])
                .is_err()
        );
        assert!(
            journal
                .reserve_claude_operation(session, operation, "send", [0x44; 32])
                .is_err()
        );
        journal.finish_claude_operation(
            session,
            operation,
            "send",
            [0x43; 32],
            ClaudeOperationReceipt::Accepted,
        )?;
        assert_eq!(
            journal.reserve_claude_operation(session, operation, "send", [0x43; 32])?,
            ClaudeOperationReceipt::Accepted
        );
        Ok(())
    }

    #[test]
    fn interrupted_edit_remains_reserved_across_login_and_request_changes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let id = Uuid::new_v4();
        let (intent, cut) = creation_fingerprints();
        let journal = Journal::open(&dir)?;
        assert_eq!(journal.prior_edit(id, intent)?, None);
        assert_eq!(
            journal.reserve_fork(id, intent, cut)?,
            CreationReservation::Reserved
        );
        drop(journal);
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.prior_edit(id, intent)?,
            Some(CreationReservation::Unknown)
        );
        assert!(journal.prior_edit(id, [0x32; 32]).is_err());
        assert_eq!(
            journal.reserve_fork(Uuid::new_v4(), [0x32; 32], cut)?,
            CreationReservation::Unknown
        );
        let failure = DispatchFailure::Unknown(anyhow::anyhow!("revert acknowledged, turn lost"));
        assert!(journal.release_pending(id, intent, cut, &failure).is_err());
        Ok(())
    }

    #[test]
    fn created_and_completed_creation_receipts_are_reused_not_redispatched() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let request_id = Uuid::new_v4();
        let thread_id = Uuid::new_v4();
        let another_thread = Uuid::new_v4();
        let (intent, runtime) = creation_fingerprints();
        let journal = Journal::open(&dir)?;

        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Reserved
        );
        journal.record_created(request_id, intent, runtime, thread_id)?;
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Created {
                thread_id,
                complete: false
            }
        );
        assert!(
            journal
                .record_created(request_id, intent, runtime, another_thread)
                .is_err()
        );

        drop(journal);
        let journal = Journal::open(&dir)?;
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Created {
                thread_id,
                complete: false
            }
        );
        journal.mark_complete(request_id, intent, runtime, thread_id)?;
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Created {
                thread_id,
                complete: true
            }
        );
        journal.mark_complete(request_id, intent, runtime, thread_id)?;
        assert!(
            journal
                .mark_complete(request_id, intent, runtime, another_thread)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn creation_release_requires_not_sent_and_only_removes_pending_rows() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = crate::Directory::open(temp.path().join("profile"))?;
        let request_id = Uuid::new_v4();
        let thread_id = Uuid::new_v4();
        let (intent, runtime) = creation_fingerprints();
        let journal = Journal::open(&dir)?;

        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Reserved
        );
        assert!(
            journal
                .release_pending(
                    request_id,
                    intent,
                    runtime,
                    &DispatchFailure::Unknown(anyhow::anyhow!("possibly sent"))
                )
                .is_err()
        );
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Unknown
        );
        assert!(
            journal
                .release_pending(
                    request_id,
                    intent,
                    [0x73; 32],
                    &DispatchFailure::NotSent(anyhow::anyhow!("definitely not sent"))
                )
                .is_err()
        );
        journal.release_pending(
            request_id,
            intent,
            runtime,
            &DispatchFailure::NotSent(anyhow::anyhow!("definitely not sent")),
        )?;
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Reserved
        );

        journal.record_created(request_id, intent, runtime, thread_id)?;
        assert!(
            journal
                .release_pending(
                    request_id,
                    intent,
                    runtime,
                    &DispatchFailure::NotSent(anyhow::anyhow!("not sent"))
                )
                .is_err()
        );
        assert_eq!(
            journal.reserve_creation(request_id, intent, runtime)?,
            CreationReservation::Created {
                thread_id,
                complete: false
            }
        );
        journal.mark_complete(request_id, intent, runtime, thread_id)?;
        assert!(
            journal
                .release_pending(
                    request_id,
                    intent,
                    runtime,
                    &DispatchFailure::NotSent(anyhow::anyhow!("not sent"))
                )
                .is_err()
        );
        Ok(())
    }
}
