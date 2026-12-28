//! Keep the previous image until the receipt and new selection commit together.
use super::{AccountSwitchJournal, AccountSwitchPhase, AccountSwitchReservation, open_connection};
use crate::zcode_login_dpapi::{protect_private_data, unprotect_private_data};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;
use zeroize::Zeroizing;

const LIMIT: usize = 12 * 1024 * 1024;

pub struct CodexSwitchBackup<'a> {
    pub scope: [u8; 32],
    pub restore: &'a [u8],
    // Selecting the original native account releases the stored baseline.
    pub selection: Option<&'a [u8]>,
}

pub(super) fn initialize(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS codex_switch_restore (
           request TEXT PRIMARY KEY NOT NULL,
           scope BLOB NOT NULL CHECK(length(scope)=32),
           sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 1 AND 12587008),
           selection BLOB CHECK(selection IS NULL OR length(selection) BETWEEN 1 AND 12587008)
         );
         CREATE TABLE IF NOT EXISTS codex_active_selection (
           scope BLOB PRIMARY KEY NOT NULL CHECK(length(scope)=32),
           sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 1 AND 12587008)
         )",
    )?;
    Ok(())
}

fn entropy(scope: &[u8; 32], request: Option<Uuid>) -> Vec<u8> {
    let mut data = b"codex-account-switch-v1".to_vec();
    data.extend_from_slice(scope);
    if let Some(request) = request {
        data.extend_from_slice(request.as_bytes());
    }
    data
}

impl AccountSwitchJournal {
    pub fn has_pending_codex_switch(&self) -> Result<bool> {
        let connection = open_connection(&self.0)?;
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM codex_switch_restore)",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn reserve_codex(
        &self,
        request: Uuid,
        target: &str,
        source_fingerprint: [u8; 32],
        target_fingerprint: [u8; 32],
        backup: CodexSwitchBackup<'_>,
    ) -> Result<AccountSwitchReservation> {
        let scope = backup.scope;
        let restore = protect_private_data(backup.restore, &entropy(&scope, Some(request)), LIMIT)?;
        let selection = backup
            .selection
            .map(|data| protect_private_data(data, &entropy(&scope, None), LIMIT))
            .transpose()?;
        self.reserve_with(request, target, source_fingerprint, target_fingerprint, |tx| {
            tx.execute(
                "INSERT INTO codex_switch_restore(request,scope,sealed,selection) VALUES(?1,?2,?3,?4)",
                params![request.to_string(), &scope[..], restore, selection],
            )?;
            Ok(())
        })
    }

    pub fn codex_selection(&self, scope: [u8; 32]) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let connection = open_connection(&self.0)?;
        let sealed: Option<Vec<u8>> = connection
            .query_row(
                "SELECT sealed FROM codex_active_selection WHERE scope=?1",
                [&scope[..]],
                |row| row.get(0),
            )
            .optional()?;
        sealed
            .map(|bytes| unprotect_private_data(&bytes, &entropy(&scope, None), LIMIT))
            .transpose()
    }

    pub fn codex_restore(
        &self,
        scope: [u8; 32],
        request: Uuid,
    ) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let connection = open_connection(&self.0)?;
        let sealed: Option<Vec<u8>> = connection
            .query_row(
                "SELECT sealed FROM codex_switch_restore WHERE scope=?1 AND request=?2",
                params![&scope[..], request.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        sealed
            .map(|bytes| unprotect_private_data(&bytes, &entropy(&scope, Some(request)), LIMIT))
            .transpose()
    }
}

pub(super) fn finish(tx: &Transaction<'_>, request: Uuid, phase: AccountSwitchPhase) -> Result<()> {
    let id = request.to_string();
    if phase == AccountSwitchPhase::Complete {
        tx.execute(
            "DELETE FROM codex_active_selection WHERE scope=(SELECT scope FROM codex_switch_restore WHERE request=?1)",
            [&id],
        )?;
        tx.execute(
            "INSERT INTO codex_active_selection(scope,sealed)
             SELECT scope,selection FROM codex_switch_restore WHERE request=?1 AND selection IS NOT NULL",
            [&id],
        )?;
    }
    tx.execute("DELETE FROM codex_switch_restore WHERE request=?1", [&id])?;
    Ok(())
}
