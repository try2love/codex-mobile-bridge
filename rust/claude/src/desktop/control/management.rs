//! These operations belong to Desktop's LocalSessions API. They never cross
//! the CLI/SSH command boundary, including when the native IDs happen to match.
use super::{
    CHANGED, Change, Command, Connector, Control, INVALID, Library, NOT_IDLE, PREFIX, Session,
    UNAVAILABLE, account, checked_id, digest, eligible, guard, profile,
};
use crate::HistoryEvent;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Action {
    Session(Command),
    Archive(Archive),
    Fork(Fork),
}

impl Action {
    pub(super) fn write(&self) -> Option<(&'static str, Uuid)> {
        match self {
            Self::Session(command) => command.write(),
            Self::Archive(request) => Some(("archive", request.operation_id)),
            Self::Fork(request) => Some(("fork", request.operation_id)),
        }
    }

    pub(super) fn generation(&self) -> Option<Uuid> {
        match self {
            Self::Session(command) => command.generation(),
            Self::Archive(_) => None,
            Self::Fork(request) => Some(request.owner_generation),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Fork {
    operation_id: Uuid,
    owner_generation: Uuid,
    session_guard: String,
    message_id: Uuid,
}

impl Fork {
    pub(super) fn parse(value: Value) -> Result<Self> {
        let request: Self = serde_json::from_value(value).context(INVALID)?;
        ensure!(
            !request.operation_id.is_nil()
                && !request.owner_generation.is_nil()
                && !request.message_id.is_nil()
                && crate::valid_guard(&request.session_guard),
            INVALID
        );
        Ok(request)
    }
}

// The display event ID can also be a synthetic fallback. Only issue handles
// for native, unique mainline assistant records actually shown on this page.
pub(in crate::desktop) fn project_anchors(
    scope: Uuid,
    anchors: &mut HashMap<(String, Uuid), String>,
    id: &str,
    events: &[HistoryEvent],
    result: &mut Value,
) -> Result<()> {
    let mut candidates = HashMap::new();
    for event in events {
        let row = &event.data;
        let Ok(native) = checked_id(&row["uuid"]) else {
            continue;
        };
        let eligible = row["type"] == "assistant"
            && row["parent_tool_use_id"].is_null()
            && [
                "isSynthetic",
                "isMeta",
                "isSidechain",
                "isCompactSummary",
                "isVirtual",
                "isApiErrorMessage",
            ]
            .iter()
            .all(|flag| row[flag].is_null() || row[flag] == false);
        candidates
            .entry(native)
            .and_modify(|unique| *unique = false)
            .or_insert(eligible);
    }
    let messages = result["messages"].as_array_mut().context(INVALID)?;
    if anchors.len() + messages.len() > 8192 {
        anchors.clear();
    }
    for message in messages {
        let Some(native) = message["eventId"].as_str() else {
            continue;
        };
        if message["role"] != "assistant" || candidates.get(native) != Some(&true) {
            continue;
        }
        let handle = Uuid::new_v5(&scope, &serde_json::to_vec(&(id, native))?);
        anchors.insert((id.into(), handle), native.to_owned());
        message["forkMessageId"] = json!(handle);
    }
    result["capabilities"]["fork"] = json!(true);
    Ok(())
}

impl Library {
    pub(super) fn fork<C: Connector>(
        &mut self,
        connector: &mut C,
        id: &str,
        request: &Fork,
        submit: impl FnOnce(&mut C, Change) -> Result<Value>,
    ) -> Result<Uuid> {
        let parent = self.sessions.get(id).context(CHANGED)?;
        ensure!(
            parent.surface == "code" && connector.supports("code", "mobileFork"),
            UNAVAILABLE
        );
        let anchor = self
            .anchors
            .get(&(id.into(), request.message_id))
            .context(CHANGED)?;
        let owner = self.owners.get(id).context(CHANGED)?;
        ensure!(owner.generation == request.owner_generation, CHANGED);
        let expected = format!("local_{}", request.operation_id);
        ensure!(
            !self
                .sessions
                .values()
                .any(|row| row.surface == "code" && row.native == expected),
            CHANGED
        );
        let current = account(connector)?;
        let row = parent.fresh(connector)?;
        ensure!(
            owner.account == digest(&current["current"])?
                && row["permissionMode"] == owner.permission
                && request.session_guard == guard(self.scope, parent, &row)?,
            CHANGED
        );
        parent.idle(&row)?;
        let reply = submit(
            connector,
            Change {
                surface: "code",
                method: "mobileFork",
                args: json!([parent.native, {"id":request.operation_id, "messageId":anchor}]),
            },
        )?;
        ensure!(reply["sessionId"] == expected, CHANGED);
        let row = connector.call("code", "getSession", json!([expected]))?;
        let child = Session::parse("code", &row)?;
        ensure!(
            child.native == expected
                && child.cwd == parent.cwd
                && child.native_cwd == parent.native_cwd
                && child.folders == parent.folders
                && row["isArchived"] == false
                && row["permissionMode"] == owner.permission
                && digest(&account(connector)?["current"])? == owner.account,
            CHANGED
        );
        let thread = Uuid::new_v5(&self.scope, &serde_json::to_vec(&child)?);
        self.sessions.insert(format!("{PREFIX}{thread}"), child);
        Ok(thread)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Archive {
    operation_id: Uuid,
    profile_identity: String,
    session_guard: String,
    archived: bool,
    #[serde(default)]
    disconnect: bool,
}

impl Archive {
    pub(super) fn parse(value: Value) -> Result<Self> {
        let request: Self = serde_json::from_value(value).context(INVALID)?;
        ensure!(
            !request.operation_id.is_nil()
                && crate::valid_guard(&request.session_guard)
                && crate::valid_guard(&request.profile_identity)
                && (!request.disconnect || request.archived),
            INVALID
        );
        Ok(request)
    }

    pub(super) fn result(&self, id: &str, status: &str, replayed: bool) -> Value {
        let status = if status == "accepted" {
            "confirmed"
        } else {
            status
        };
        json!({"id":id,"operationId":self.operation_id,"archived":self.archived,"status":status,"replayed":replayed})
    }
}

impl Session {
    pub(in crate::desktop) fn can_archive(&self, connector: &impl Connector) -> bool {
        self.surface == "code"
            && connector.supports("code", "mobileArchiveState")
            && connector.supports("code", "mobileArchive")
    }
}

pub(in crate::desktop) fn preview_archive(
    scope: Uuid,
    session: &Session,
    row: &Value,
    result: &mut Value,
) -> Result<()> {
    if eligible(session, row) {
        result["capabilities"]["archive"] = json!(true);
    } else if row["isArchived"] == true && row["isRunning"] == false && !session.cwd.is_empty() {
        result["capabilities"]["unarchive"] = json!(true);
        result["profileIdentity"] = json!(profile(scope, session)?);
        result["sessionGuard"] = json!(guard(scope, session, row)?);
    }
    Ok(())
}

/// Only the two state commitments cross the storage boundary. Reconciliation
/// after reconnect needs the original scope, independent of the mailbox nonce.
pub struct ArchiveProof {
    observed: [u8; 32],
    target: [u8; 32],
    state: Value,
    session: String,
}

impl ArchiveProof {
    pub fn observed(&self) -> [u8; 32] {
        self.observed
    }
    pub fn target(&self) -> [u8; 32] {
        self.target
    }
    pub fn members(&self) -> Result<Vec<Uuid>> {
        self.state["archiveFlags"]
            .as_object()
            .context(CHANGED)?
            .keys()
            .map(|native| super::receipt_key("code", native))
            .collect()
    }

    fn read(connector: &mut impl Connector, session: &Session, archived: bool) -> Result<Self> {
        ensure!(
            session.can_archive(connector) && !session.cwd.is_empty(),
            UNAVAILABLE
        );
        let current = account(connector)?;
        let state = connector.call("code", "mobileArchiveState", json!([session.native]))?;
        let row = &state["session"];
        ensure!(
            Session::parse("code", row)? == *session
                && state["runtimeKnown"] == true
                && state["archiveSafe"].is_boolean()
                && row["isRunning"].is_boolean(),
            CHANGED
        );
        let mut flags: BTreeMap<String, bool> =
            serde_json::from_value(state["archiveFlags"].clone()).context(CHANGED)?;
        let root = row["isArchived"].as_bool().context(CHANGED)?;
        ensure!(
            flags.get(&session.native) == Some(&root)
                && flags.len() <= 4096
                && flags.keys().all(|key| !key.trim().is_empty()
                    && key.len() <= 4096
                    && !key.chars().any(char::is_control)),
            CHANGED
        );
        let running = state["runningIds"].as_array().context(CHANGED)?;
        let mut seen = HashSet::new();
        for id in running {
            let id = checked_id(id)?;
            ensure!(flags.contains_key(id) && seen.insert(id), CHANGED);
        }
        ensure!(state["archiveSafe"] != true || running.is_empty(), CHANGED);
        let commitment = |flags: &BTreeMap<String, bool>| -> Result<[u8; 32]> {
            Ok(Sha256::digest(serde_json::to_vec(&(session, &current["current"], flags))?).into())
        };
        let observed = commitment(&flags)?;
        if archived {
            for flag in flags.values_mut() {
                *flag = true;
            }
        } else {
            flags.insert(session.native.clone(), false);
        }
        Ok(Self {
            observed,
            target: commitment(&flags)?,
            state,
            session: session.native.clone(),
        })
    }
}

impl Library {
    pub fn archive_proof(
        &self,
        connector: &mut impl Connector,
        request: &Control,
    ) -> Result<Option<ArchiveProof>> {
        let Action::Archive(archive) = &request.command else {
            return Ok(None);
        };
        let session = self.sessions.get(&request.id).context(CHANGED)?;
        ensure!(
            profile(self.scope, session)? == archive.profile_identity,
            CHANGED
        );
        Ok(Some(ArchiveProof::read(
            connector,
            session,
            archive.archived,
        )?))
    }

    pub fn archive<C: Connector>(
        &mut self,
        connector: &mut C,
        request: Control,
        proof: ArchiveProof,
        submit: impl FnOnce(&mut C, Change) -> Result<Value>,
    ) -> Result<Value> {
        let Action::Archive(archive) = &request.command else {
            anyhow::bail!(INVALID)
        };
        let session = self.sessions.get(&request.id).context(CHANGED)?;
        let state = &proof.state;
        let row = &state["session"];
        ensure!(
            session.can_archive(connector)
                && proof.session == session.native
                && guard(self.scope, session, row)? == archive.session_guard,
            CHANGED
        );
        if proof.observed == proof.target {
            return Ok(request.result("accepted", false));
        }
        ensure!(
            row["isArchived"] != archive.archived && (!archive.archived || eligible(session, row)),
            CHANGED
        );
        ensure!(
            state["archiveSafe"] == true
                || (archive.disconnect && connector.supports("code", "interrupt")),
            NOT_IDLE
        );
        let expected = json!({"archiveFlags":state["archiveFlags"], "runningIds":state["runningIds"],
            "session":{"cwd":row["cwd"],"originCwd":row["originCwd"],"userSelectedFolders":row["userSelectedFolders"],
            "permissionMode":row["permissionMode"],"lastActivityAt":row["lastActivityAt"],"title":row["title"]}});
        self.owners.retain(|id, _| {
            self.sessions.get(id).is_some_and(|known| {
                known.surface != "code" || state["archiveFlags"].get(&known.native).is_none()
            })
        });
        let reply = submit(
            connector,
            Change {
                surface: "code",
                method: "mobileArchive",
                args: json!([session.native, {"archived":archive.archived, "disconnect":archive.disconnect,"expected":expected}]),
            },
        )?;
        if reply["archiveNotSent"] == true {
            return Ok(request.result("rejected", false));
        }
        ensure!(reply["status"] == "accepted", CHANGED);
        let after = ArchiveProof::read(connector, session, archive.archived)?;
        ensure!(after.observed == proof.target, CHANGED);
        Ok(request.result("accepted", false))
    }
}
