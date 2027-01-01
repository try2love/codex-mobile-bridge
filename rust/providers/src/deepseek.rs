//! Read the explicitly selected Harness profile through its own plugin. The
//! desktop account panel and the CLI gateway share the same identity checks.
mod connection;
mod control;
mod creation;
mod identity;
mod notifications;
mod transcript;
pub mod web;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use uuid::Uuid;

pub use connection::{SessionWatch, Verified};
pub use control::{
    Answer, ControlState, ExpectedGoal, GoalChange, Message, Mode, Operation, Prepared, Selection,
    WorkspaceMembership,
};
pub use creation::Creation;
pub use identity::{CHANGED, Pinned, discover, private_json};
pub use notifications::{Notice, NotificationScanner};

const INVALID: &str = "Harness 历史响应无效";
const MAX_SEQUENCE: u64 = (1 << 53) - 1;

#[derive(Deserialize)]
struct Listing {
    connected: bool,
    sessions: Vec<Session>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    id: String,
    title: String,
    cwd: String,
    archived: Option<bool>,
    updated_at: Option<Value>,
    project_id: Option<String>,
    project_name: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    #[serde(default)]
    connection_state: Value,
    #[serde(default)]
    runtime_known: Value,
    open_turn_start_seq: Option<u64>,
    #[serde(default)]
    status: Value,
    #[serde(default)]
    requests: Value,
    #[serde(default)]
    capabilities: Value,
    #[serde(default)]
    goal: Value,
    #[serde(default)]
    permission_mode: Value,
    #[serde(default)]
    permission_label: Value,
    #[serde(default)]
    collaboration_mode: Value,
    #[serde(default)]
    suggestion_seq: Value,
    #[serde(default)]
    context_usage: Value,
}

impl Session {
    fn pressure(&self) -> Option<Value> {
        let usage = &self.context_usage;
        let used = usage["usedTokens"]
            .as_u64()
            .filter(|n| *n <= MAX_SEQUENCE)?;
        let limit = usage["contextWindow"]
            .as_u64()
            .filter(|n| (1..=MAX_SEQUENCE).contains(n))?;
        let pressure = usage["pressureTokens"]
            .as_u64()
            .filter(|n| *n <= MAX_SEQUENCE);
        Some(
            json!({"usedTokens":used,"contextWindow":limit,"pressureTokens":pressure,
            "estimated":usage["estimated"].as_bool()?}),
        )
    }

    // The native controller can reuse the same id in another profile. Scope
    // client caches, deep links and selected projects to the plugin instance.
    fn public_uuid(&self, instance: Uuid) -> Uuid {
        Uuid::new_v5(&instance, self.id.as_bytes())
    }

    fn public_id(&self, instance: Uuid) -> String {
        self.public_uuid(instance).to_string()
    }

    fn summary(&self, instance: Uuid) -> Value {
        let updated = self
            .updated_at
            .as_ref()
            .filter(|v| v.is_number() || v.is_string());
        json!({"id":self.public_id(instance),"provider":"deepseek","host":"local",
            "backend":"deepseek","mode":"desktop","title":self.title,"cwd":self.cwd,
            "updatedAt":updated,"archived":self.archived,"projectId":self.project_id,
            "projectName":self.project_name,"model":self.model,"effort":self.effort,
            "contextUsage":self.pressure(),
            "connected":false,"readOnly":true,"runtimeKnown":false,"requests":[],
            "connectionState":"history-only","status":"unknown",
            "capabilities":{"resume":false,"send":false,"interrupt":false,"approve":false,
              "organization":self.capabilities["organization"] == true,
              "rename":false,"archive":false,"unarchive":false,"create":false,"models":false,
              "effort":false,"permissions":false,"attachments":false,"skills":false,"queue":false,"steer":false,
              "plan":false,"goal":false}})
    }
}

#[derive(Deserialize)]
struct Detail {
    connected: bool,
    session: Session,
    records: Vec<Value>,
    history: History,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    before: Option<String>,
    has_more: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    sid: String,
    seq: u64,
    before: u64,
}

impl Cursor {
    fn parse(encoded: &str, sid: &str) -> Result<Self> {
        ensure!(encoded.len() <= 2048, INVALID);
        let cursor: Self = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded)?)?;
        ensure!(
            cursor.sid == sid && cursor.before <= cursor.seq && cursor.seq <= MAX_SEQUENCE,
            INVALID
        );
        Ok(cursor)
    }
}

#[derive(Clone, Serialize)]
pub struct ImageSource {
    seq: u64,
    part: usize,
    #[serde(skip)]
    endpoint: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub media_type: String,
    pub data: String,
}

pub struct Page {
    pub session: Value,
    pub messages: Vec<Value>,
    pub revision: String,
    pub before: Option<String>,
    pub images: Vec<(String, ImageSource)>,
    pub edits: std::collections::HashMap<String, bridge_domain::recorded_edit::EditEvidence>,
}

fn history_proof(generation: Uuid, scope: &[u8], raw: &str) -> Result<Hmac<Sha256>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(generation.as_bytes())?;
    mac.update(scope);
    mac.update(raw.as_bytes());
    Ok(mac)
}

impl connection::Reader<'_> {
    async fn sessions(&self) -> Result<Vec<Session>> {
        let list = self.list().await?;
        ensure!(list.connected && list.sessions.len() <= 10000, INVALID);
        let mut ids = HashSet::new();
        for row in &list.sessions {
            ensure!(
                !row.id.trim().is_empty()
                    && row.id.len() <= 512
                    && !row.id.chars().any(char::is_control)
                    && ids.insert(&row.id)
                    && row.archived.is_some()
                    && row.title.len() <= 16384
                    && row.cwd.len() <= 32768,
                INVALID
            );
        }
        Ok(list.sessions)
    }

    async fn target(&self, instance: Uuid, id: &str) -> Result<Session> {
        // The plugin filters child agents only in list, never in detail/image.
        self.sessions()
            .await?
            .into_iter()
            .find(|row| row.public_id(instance) == id)
            .context("找不到已绑定档案的顶层聊天")
    }
}

impl Verified {
    // The public list omits running state and pending requests. Changes to
    // either can arrive without a new history record or updatedAt value.
    pub async fn watch_revisions(
        &self,
        generation: Uuid,
        selected: &HashSet<String>,
    ) -> Result<(u64, HashMap<String, u64>)> {
        let reader = self.connect().await?;
        let rows = reader.sessions().await?;
        let stamp = |items: &[Session]| -> Result<u64> {
            let hash = Sha256::digest(serde_json::to_vec(&(generation, self.generation(), items))?);
            Ok(u64::from_le_bytes(hash[..8].try_into()?))
        };
        let mut sessions = HashMap::new();
        if !selected.is_empty() {
            for row in &rows {
                let id = row.public_id(self.pinned.instance_id);
                if selected.contains(&id) {
                    sessions.insert(id, stamp(std::slice::from_ref(row))?);
                }
            }
        }
        Ok((stamp(&rows)?, sessions))
    }

    pub async fn sessions(&self) -> Result<Vec<Value>> {
        let reader = self.connect().await?;
        Ok(reader
            .sessions()
            .await?
            .iter()
            .map(|row| row.summary(self.pinned.instance_id))
            .collect())
    }

    pub async fn project(&self, id: &str) -> Result<PathBuf> {
        let reader = self.connect().await?;
        let session = reader.target(self.pinned.instance_id, id).await?;
        Ok(session.project()?.0)
    }

    pub async fn history_image(&self, id: &str, source: &ImageSource) -> Result<Image> {
        let reader = self.connect().await?;
        let session = reader.target(self.pinned.instance_id, id).await?;
        ensure!(self.generation() == source.endpoint, CHANGED);
        reader.image(&session.id, source).await
    }

    pub async fn page(
        &self,
        generation: Uuid,
        id: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<Page> {
        ensure!((1..=100).contains(&limit), INVALID);
        let reader = self.connect().await?;
        let instance = self.pinned.instance_id;
        let session = reader.target(instance, id).await?;
        let summary = session.summary(instance);
        let scope = serde_json::to_vec(&(self.generation(), &summary))?;
        // A plugin cursor is plain base64 JSON. Bind it to the visible owner,
        // endpoint, project and this enablement before accepting another page.
        let sign = |raw: &str| history_proof(generation, &scope, raw);
        let mut native = None;
        let mut previous = None;
        if let Some(token) = before {
            let (raw, tag) = token.split_once('.').context(CHANGED)?;
            ensure!(raw.len() <= 2048 && tag.len() == 64, CHANGED);
            sign(raw)?
                .verify_slice(&hex::decode(tag)?)
                .context(CHANGED)?;
            previous = Some(Cursor::parse(raw, &session.id)?);
            native = Some(raw);
        }
        let detail = reader.detail(&session.id, native, limit).await?;
        ensure!(
            detail.connected
                && detail.session.id == session.id
                && detail.session.cwd == session.cwd
                && detail.session.project_id == session.project_id
                && detail.session.updated_at == session.updated_at,
            CHANGED
        );
        let history = detail.history;
        ensure!(history.has_more == history.before.is_some(), INVALID);
        let next = history
            .before
            .as_deref()
            .map(|raw| Cursor::parse(raw, &session.id))
            .transpose()?;
        if let (Some(prev), Some(next)) = (&previous, &next) {
            ensure!(prev.seq == next.seq && next.before < prev.before, CHANGED);
        }
        // maxMessages is a message quota, not an event count. Turn markers
        // and activity records may be returned in addition to these messages.
        ensure!(detail.records.len() <= 16384, INVALID);
        let mut last = None;
        for record in &detail.records {
            let seq = record["event"]["seq"].as_u64().context(INVALID)?;
            ensure!(
                seq <= MAX_SEQUENCE
                    && last.is_none_or(|older| older < seq)
                    && previous.as_ref().is_none_or(|prev| seq < prev.before)
                    && next
                        .as_ref()
                        .is_none_or(|next| next.before <= seq && seq <= next.seq),
                INVALID
            );
            last = Some(seq);
        }
        let through = previous.or(next).map(|cursor| cursor.seq).or(last);
        let revision = hex::encode(Sha256::digest(serde_json::to_vec(&(
            self.generation(),
            &summary,
            through,
        ))?));
        let before = match history.before {
            Some(raw) => Some(format!(
                "{raw}.{}",
                hex::encode(sign(&raw)?.finalize().into_bytes())
            )),
            None => None,
        };
        let mut images = Vec::new();
        let mut edits = std::collections::HashMap::new();
        let messages = transcript::messages(
            &mut edits,
            &detail.records,
            self.generation(),
            |source| {
                let image_id = hex::encode(Sha256::digest(
                    serde_json::to_vec(&(id, self.generation(), &source)).unwrap(),
                ));
                images.push((image_id.clone(), source));
                image_id
            },
            |seq| {
                if session.capabilities["fork"] != true || session.archived != Some(false) {
                    return Ok(None);
                }
                let proof = sign(&format!("fork:{seq}"))?.finalize().into_bytes();
                Ok(Some(format!("{seq}.{}", hex::encode(proof))))
            },
        )?;
        Ok(Page {
            session: summary,
            messages,
            revision,
            before,
            images,
            edits,
        })
    }
}
