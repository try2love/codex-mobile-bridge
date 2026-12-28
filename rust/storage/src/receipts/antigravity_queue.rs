//! A queued message has one durable operation ID. A native callback consumes
//! only rows explicitly assigned to its live binding and user turn.
use super::{Journal, open_connection};
use anyhow::{Result, ensure};
use rusqlite::{TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

// The complete batch, including JSON escaping, must fit the private CLI reply.
const MAX_TEXT_BYTES: usize = 32 * 1024;
const MAX_ITEMS: i64 = 16;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QueueMode {
    Queue,
    Steer,
}

impl QueueMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Steer => "steer",
        }
    }
}

#[derive(Serialize)]
pub enum QueueChange {
    Enqueue { mode: QueueMode, text: String },
    Switch { id: Uuid, mode: QueueMode },
    Remove { id: Uuid, edit: bool },
}

pub struct AntigravityQueue {
    pub account: String,
    pub session: String,
    pub binding: Uuid,
    pub turn: [u8; 32],
}

impl Journal {
    pub fn antigravity_pending(&self, account: &str, session: &str) -> Result<Vec<Value>> {
        let connection = open_connection(&self.0)?;
        let mut statement = connection.prepare(
            "SELECT id,mode,body,created FROM antigravity_queue WHERE account=?1 AND session=?2 ORDER BY rowid LIMIT 16",
        )?;
        let rows = statement.query_map(params![account, session], |row| {
            Ok(json!({"id":row.get::<_,String>(0)?, "mode":row.get::<_,String>(1)?,
                "text":row.get::<_,String>(2)?, "createdAt":row.get::<_,i64>(3)?, "status":"queued"}))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn change_antigravity_queue(
        &self,
        scope: &AntigravityQueue,
        operation: Uuid,
        change: QueueChange,
    ) -> Result<Option<String>> {
        let AntigravityQueue {
            account,
            session,
            binding,
            turn,
        } = scope;
        ensure!(!operation.is_nil() && !binding.is_nil() && account.len() == 64);
        ensure!(Uuid::parse_str(session)?.get_version_num() == 5);
        let target: [u8; 32] = Sha256::digest(serde_json::to_vec(&("queue", operation))?).into();
        let intent: [u8; 32] = Sha256::digest(serde_json::to_vec(&(
            account, session, binding, turn, &change,
        ))?)
        .into();
        let mut connection = open_connection(&self.0)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let operation = operation.to_string();
        let inserted = tx.execute(
            "INSERT INTO antigravity_operations(operation,target,intent,accepted) VALUES (?1,?2,?3,1) ON CONFLICT DO NOTHING",
            params![operation,target,intent],
        )?;
        if inserted == 0 {
            ensure!(tx.query_row(
                "SELECT accepted FROM antigravity_operations WHERE operation=?1 AND target=?2 AND intent=?3",
                params![operation,target,intent], |row| row.get::<_,bool>(0),
            )?);
            // The editor persists its draft before removal. Do not retain a
            // second copy of removed text or invent an empty successful edit.
            ensure!(!matches!(change, QueueChange::Remove { edit: true, .. }));
            return Ok(None);
        }
        let mut edited = None;
        match change {
            QueueChange::Enqueue { mode, text } => {
                ensure!(
                    !text.trim().is_empty() && !text.contains('\0') && text.len() <= MAX_TEXT_BYTES
                );
                let (count, bytes): (i64, i64) = tx.query_row(
                    "SELECT count(*),coalesce(sum(length(cast(body AS BLOB))),0) FROM antigravity_queue WHERE account=?1 AND session=?2",
                    params![account,session], |row| Ok((row.get(0)?,row.get(1)?)),
                )?;
                ensure!(
                    count < MAX_ITEMS && usize::try_from(bytes)? <= MAX_TEXT_BYTES - text.len(),
                    "待发队列已满"
                );
                tx.execute(
                    "INSERT INTO antigravity_queue(id,account,session,binding,turn,mode,body,created) VALUES (?1,?2,?3,?4,?5,?6,?7,unixepoch()*1000)",
                    params![operation,account,session,binding.to_string(),turn,mode.name(),text],
                )?;
            }
            QueueChange::Switch { id, mode } => {
                ensure!(tx.execute(
                    "UPDATE antigravity_queue SET mode=?1 WHERE binding=?2 AND turn=?3 AND id=?4 AND account=?5 AND session=?6",
                    params![mode.name(),binding.to_string(),turn,id.to_string(),account,session],
                )? == 1);
            }
            QueueChange::Remove { id, edit } => {
                let text:String = tx.query_row(
                    "DELETE FROM antigravity_queue WHERE id=?1 AND account=?2 AND session=?3 RETURNING body",
                    params![id.to_string(),account,session], |row| row.get(0),
                )?;
                edited = edit.then_some(text);
            }
        }
        tx.commit()?;
        Ok(edited)
    }

    /// Commit before replying. The hook can lose its stdout at any byte.
    pub fn take_antigravity_queue(
        &self,
        scope: &AntigravityQueue,
        steer_only: bool,
    ) -> Result<Vec<String>> {
        let mut connection = open_connection(&self.0)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut statement = tx.prepare(
            "SELECT rowid,body FROM antigravity_queue WHERE account=?1 AND session=?2 AND binding=?3 AND turn=?4 AND (?5=0 OR mode='steer') ORDER BY rowid",
        )?;
        let rows = statement
            .query_map(
                params![
                    scope.account,
                    scope.session,
                    scope.binding.to_string(),
                    scope.turn,
                    steer_only
                ],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        let mut messages = Vec::with_capacity(rows.len());
        for (key, text) in rows {
            ensure!(tx.execute("DELETE FROM antigravity_queue WHERE rowid=?1", [key])? == 1);
            messages.push(text);
        }
        tx.commit()?;
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_queue_is_durable_and_only_claimed_once_by_the_intended_turn() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = crate::Directory::open(root.path().join("private"))?;
        let journal = Journal::open(&directory)?;
        let mut scope = AntigravityQueue {
            account: "b".repeat(64),
            session: Uuid::new_v5(&Uuid::NAMESPACE_URL, b"app").to_string(),
            binding: Uuid::new_v4(),
            turn: [1; 32],
        };
        let enqueue = |mode, text: &str| QueueChange::Enqueue {
            mode,
            text: text.to_owned(),
        };
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        journal.change_antigravity_queue(&scope, first, enqueue(QueueMode::Queue, "one"))?;
        journal.change_antigravity_queue(&scope, second, enqueue(QueueMode::Steer, "two"))?;
        ensure!(
            journal
                .change_antigravity_queue(&scope, first, enqueue(QueueMode::Queue, "other"))
                .is_err()
        );
        scope.turn = [2; 32];
        assert!(journal.take_antigravity_queue(&scope, false)?.is_empty());
        scope.turn = [1; 32];
        assert_eq!(journal.take_antigravity_queue(&scope, true)?, ["two"]);
        let journal = Journal::open(&directory)?;
        journal.change_antigravity_queue(&scope, second, enqueue(QueueMode::Steer, "two"))?;
        assert!(journal.take_antigravity_queue(&scope, true)?.is_empty());
        let original = scope.binding;
        scope.binding = Uuid::new_v4();
        assert!(journal.take_antigravity_queue(&scope, false)?.is_empty());
        let update = Uuid::new_v4();
        assert!(
            journal
                .change_antigravity_queue(
                    &scope,
                    update,
                    QueueChange::Switch {
                        id: first,
                        mode: QueueMode::Steer
                    }
                )
                .is_err()
        );
        scope.binding = original;
        journal.change_antigravity_queue(
            &scope,
            update,
            QueueChange::Switch {
                id: first,
                mode: QueueMode::Steer,
            },
        )?;
        journal.change_antigravity_queue(
            &scope,
            Uuid::new_v4(),
            QueueChange::Switch {
                id: first,
                mode: QueueMode::Queue,
            },
        )?;
        journal.change_antigravity_queue(
            &scope,
            update,
            QueueChange::Switch {
                id: first,
                mode: QueueMode::Steer,
            },
        )?;
        assert!(journal.take_antigravity_queue(&scope, true)?.is_empty());
        scope.account = "a".repeat(64);
        let edit = || QueueChange::Remove {
            id: first,
            edit: true,
        };
        assert!(
            journal
                .change_antigravity_queue(&scope, Uuid::new_v4(), edit())
                .is_err()
        );
        scope.account = "b".repeat(64);
        assert_eq!(
            journal
                .change_antigravity_queue(&scope, Uuid::new_v4(), edit())?
                .as_deref(),
            Some("one")
        );
        assert!(journal.take_antigravity_queue(&scope, false)?.is_empty());
        Ok(())
    }
}
