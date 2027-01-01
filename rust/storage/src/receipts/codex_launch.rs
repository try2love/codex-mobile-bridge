//! A Desktop launch is never repeated after its outcome becomes uncertain.
use super::{Journal, open_connection};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodexLaunchReservation {
    Reserved,
    Unknown,
    Complete,
    Rejected,
}

pub(super) fn initialize(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS codex_desktop_launches (
            request TEXT PRIMARY KEY NOT NULL,
            scope BLOB NOT NULL CHECK(length(scope)=32),
            intent BLOB NOT NULL CHECK(length(intent)=32),
            state TEXT NOT NULL CHECK(state IN ('unknown','complete','rejected')));
         CREATE UNIQUE INDEX IF NOT EXISTS one_unknown_codex_desktop_launch
            ON codex_desktop_launches(scope) WHERE state='unknown'",
    )?;
    Ok(())
}

fn state(value: &str) -> Result<CodexLaunchReservation> {
    Ok(match value {
        "unknown" => CodexLaunchReservation::Unknown,
        "complete" => CodexLaunchReservation::Complete,
        "rejected" => CodexLaunchReservation::Rejected,
        _ => anyhow::bail!("Codex 初始化回执无效"),
    })
}

impl Journal {
    pub fn pending_codex_launch(&self, scope: [u8; 32]) -> Result<Option<(Uuid, [u8; 32])>> {
        let row = open_connection(&self.0)?
            .query_row(
                "SELECT request,intent FROM codex_desktop_launches WHERE scope=?1 AND state='unknown'",
                [scope],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .optional()?;
        row.map(|(request, intent)| {
            Ok((
                Uuid::parse_str(&request)?,
                intent.try_into().ok().context("Codex 初始化回执无效")?,
            ))
        })
        .transpose()
    }

    pub fn codex_launch_receipt(
        &self,
        request: Uuid,
        scope: [u8; 32],
        intent: [u8; 32],
    ) -> Result<Option<CodexLaunchReservation>> {
        let row = open_connection(&self.0)?
            .query_row(
                "SELECT scope,intent,state FROM codex_desktop_launches WHERE request=?1",
                [request.to_string()],
                |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(saved_scope, saved_intent, saved_state)| {
            ensure!(
                saved_scope == scope && saved_intent == intent,
                "同一次初始化不能更改资料目录或程序"
            );
            state(&saved_state)
        })
        .transpose()
    }

    pub fn reserve_codex_launch(
        &self,
        request: Uuid,
        scope: [u8; 32],
        intent: [u8; 32],
    ) -> Result<CodexLaunchReservation> {
        ensure!(!request.is_nil(), "初始化请求标识无效");
        let mut connection = open_connection(&self.0)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let inserted = transaction.execute(
            "INSERT INTO codex_desktop_launches(request,scope,intent,state) VALUES (?1,?2,?3,'unknown')
             ON CONFLICT DO NOTHING",
            params![request.to_string(), scope, intent],
        )?;
        transaction.commit()?;
        if inserted == 1 {
            return Ok(CodexLaunchReservation::Reserved);
        }
        self.codex_launch_receipt(request, scope, intent)?
            .context("上次 Codex 启动结果待核验，不能重复启动")
    }

    /// Call only with a verified same-writer connection, or proof that no
    /// selected App/native process remains. Neither transition launches an App.
    pub fn resolve_codex_launch(
        &self,
        request: Uuid,
        scope: [u8; 32],
        intent: [u8; 32],
        complete: bool,
    ) -> Result<()> {
        ensure!(
            open_connection(&self.0)?.execute(
                "UPDATE codex_desktop_launches SET state=?4
                 WHERE request=?1 AND scope=?2 AND intent=?3 AND state='unknown'",
                params![
                    request.to_string(),
                    scope,
                    intent,
                    if complete { "complete" } else { "rejected" }
                ],
            )? == 1,
            "Codex 初始化回执已变化"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_reservations_survive_reopen_and_do_not_replay_or_change_binding() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = crate::Directory::open(root.path().join("profile"))?;
        let request = Uuid::new_v4();
        let journal = Journal::open(&directory)?;
        assert_eq!(
            journal.reserve_codex_launch(request, [1; 32], [2; 32])?,
            CodexLaunchReservation::Reserved
        );
        assert!(journal.has_pending_codex_writes()?);
        drop(journal);
        let journal = Journal::open(&directory)?;
        assert_eq!(
            journal.reserve_codex_launch(request, [1; 32], [2; 32])?,
            CodexLaunchReservation::Unknown
        );
        assert!(
            journal
                .reserve_codex_launch(request, [3; 32], [2; 32])
                .is_err()
        );
        assert!(
            journal
                .reserve_codex_launch(Uuid::new_v4(), [1; 32], [2; 32])
                .is_err()
        );
        journal.resolve_codex_launch(request, [1; 32], [2; 32], true)?;
        assert!(!journal.has_pending_codex_writes()?);
        assert_eq!(
            journal.reserve_codex_launch(request, [1; 32], [2; 32])?,
            CodexLaunchReservation::Complete
        );
        assert_eq!(journal.pending_codex_launch([1; 32])?, None);
        let next = Uuid::new_v4();
        assert_eq!(
            journal.reserve_codex_launch(next, [1; 32], [2; 32])?,
            CodexLaunchReservation::Reserved
        );
        journal.resolve_codex_launch(next, [1; 32], [2; 32], false)?;
        assert_eq!(
            journal.reserve_codex_launch(next, [1; 32], [2; 32])?,
            CodexLaunchReservation::Rejected
        );
        assert!(
            journal
                .resolve_codex_launch(next, [1; 32], [2; 32], true)
                .is_err()
        );
        Ok(())
    }
}
