//! Re-derive the native id and permissible operation from a fresh top-level
//! session. An account panel, a history id or an agent child is not a writer.
use super::{CHANGED, INVALID, MAX_SEQUENCE, Session, Verified, connection::Reader};
use crate::workspace::{ReferenceInput, resolve_references};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_domain::UploadedAttachment;
use bridge_platform::verified_path::directory_identity;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Serialize)]
pub enum Operation {
    Resume,
    Send(Message),
    Settings(Selection),
    Stop,
    Respond {
        request: Uuid,
        accept: bool,
        answers: BTreeMap<String, Answer>,
    },
}

pub(super) struct Command {
    pub action: &'static str,
    pub body: Value,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub manual_model: bool,
    pub manual_effort: bool,
    pub model_catalog_identity: String,
}

#[derive(Serialize)]
pub struct Message {
    text: String,
    references: Vec<ReferenceInput>,
    uploads: Vec<UploadedAttachment>,
    // Only the digest-checked metadata belongs in the receipt fingerprint.
    #[serde(skip)]
    images: Vec<Value>,
}

impl Message {
    pub fn new(text: String, references: Vec<ReferenceInput>) -> Self {
        Self {
            text,
            references,
            uploads: Vec::new(),
            images: Vec::new(),
        }
    }

    pub fn inline_image(&mut self, upload: &UploadedAttachment, bytes: &[u8]) {
        self.uploads.push(upload.clone());
        if let Some(mime) = &upload.image_mime {
            let mut url = format!("data:{mime};base64,");
            STANDARD.encode_string(bytes, &mut url);
            let mut image = json!({"name": upload.name});
            image["url"] = Value::String(url);
            self.images.push(image);
        }
    }

    fn command(self, id: Uuid, project: &Path, identity: &str) -> Result<Command> {
        ensure!(
            self.images.len() == self.uploads.len()
                && self.images.len() + self.references.len() <= 10
                && self.text.chars().count() <= 100_000
                && !self.text.contains('\0'),
            INVALID
        );
        let mut text = self.text;
        if !self.references.is_empty() {
            ensure!(directory_identity(project)?.object_id == identity, CHANGED);
            let files = resolve_references(project, self.references).map_err(anyhow::Error::msg)?;
            ensure!(directory_identity(project)?.object_id == identity, CHANGED);
            let mut mentions = Vec::with_capacity(files.len());
            for file in files {
                let mut path = file.path;
                ensure!(
                    !path.contains('"') && !path.chars().any(char::is_control),
                    INVALID
                );
                if file.kind == "directory" {
                    path.push('/');
                }
                mentions.push(if path.contains(char::is_whitespace) {
                    format!("@\"{path}\"")
                } else {
                    format!("@{path}")
                });
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&mentions.join("\n"));
        }
        ensure!(!text.trim().is_empty() || !self.images.is_empty(), INVALID);
        let mut body = json!({"id":id,"text":text,"mode":"send"});
        body["resolvedImages"] = Value::Array(self.images);
        Ok(Command {
            action: "send",
            body,
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    answers: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Question {
    id: String,
    question: String,
    #[serde(default)]
    options: Vec<Choice>,
    #[serde(default)]
    multi_select: bool,
    allow_custom: Option<bool>,
}

#[derive(Deserialize, Serialize)]
struct Choice {
    label: String,
    description: Option<String>,
}

impl Question {
    fn valid(&self) -> bool {
        let mut labels = HashSet::new();
        !self.id.trim().is_empty()
            && self.id.len() <= 256
            && !self.id.chars().any(char::is_control)
            && !matches!(self.id.as_str(), "__proto__" | "constructor" | "prototype")
            && !self.question.trim().is_empty()
            && self.question.len() <= 16384
            && self.options.len() <= 128
            && (!self.options.is_empty() || self.allow_custom != Some(false))
            && self.options.iter().all(|o| {
                !o.label.trim().is_empty()
                    && o.label != "__custom__"
                    && o.label.len() <= 4096
                    && labels.insert(&o.label)
                    && o.description.as_ref().is_none_or(|d| d.len() <= 4096)
            })
    }

    fn validate(&self, reply: &Answer) -> Result<()> {
        let mut seen = HashSet::new();
        let mut selected = 0;
        let mut written = 0;
        for value in &reply.answers {
            ensure!(
                !value.trim().is_empty()
                    && value.encode_utf16().count() <= 20000
                    && seen.insert(value),
                INVALID
            );
            if self.options.iter().any(|option| option.label == *value) {
                selected += 1;
            } else {
                written += 1;
            }
        }
        // The plugin separates option labels and an optional supplementary
        // answer. A single-choice selection can still have a written note.
        ensure!(
            selected + written > 0
                && (self.multi_select || selected <= 1)
                && (written == 0 || (written == 1 && self.allow_custom != Some(false))),
            INVALID
        );
        Ok(())
    }
}

struct Pending {
    native: Uuid,
    tool: String,
    input: Input,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Input {
    Approval { reason: String },
    Questions { questions: Vec<Question> },
}

impl Pending {
    fn parse(request: &Value) -> Option<Self> {
        let raw = request["id"].as_str()?;
        let native = Uuid::parse_str(raw).ok()?;
        let tool = request["tool"].as_str()?;
        if native.is_nil()
            || native.to_string() != raw
            || tool.trim().is_empty()
            || tool.len() > 256
            || tool.chars().any(char::is_control)
            || request["input"].as_object()?.len() != 1
        {
            return None;
        }
        let input = if request["needsInput"].as_bool()? {
            let questions: Vec<Question> =
                serde_json::from_value(request["input"]["questions"].clone()).ok()?;
            let mut ids = HashSet::new();
            if questions.is_empty()
                || questions.len() > 32
                || !questions.iter().all(|q| q.valid() && ids.insert(&q.id))
            {
                return None;
            }
            Input::Questions { questions }
        } else {
            let reason = request["input"]["reason"].as_str()?;
            if reason.len() > 16384 {
                return None;
            }
            Input::Approval {
                reason: reason.to_owned(),
            }
        };
        Some(Self {
            native,
            tool: tool.to_owned(),
            input,
        })
    }

    fn validate(&self, accept: bool, answers: &BTreeMap<String, Answer>) -> Result<()> {
        match &self.input {
            Input::Approval { .. } => ensure!(answers.is_empty(), INVALID),
            Input::Questions { questions } => {
                ensure!(accept && answers.len() == questions.len(), INVALID);
                for question in questions {
                    question.validate(answers.get(&question.id).context(INVALID)?)?;
                }
            }
        }
        Ok(())
    }
}

pub struct ControlState {
    public_id: String,
    summary: Value,
    sid: String,
    pub owner: [u8; 32],
    pub version: [u8; 32],
    pub ready: bool,
    pub active: bool,
    pub can_send: bool,
    pub supports_images: bool,
    pub can_stop: bool,
    pub can_choose_model: bool,
    pub catalog_identity: String,
    pub account_scope: [u8; 32],
    capabilities: Value,
    models: Vec<Value>,
    project: PathBuf,
    directory: String,
    step: [u8; 32],
    turn: Option<u64>,
    pending: Vec<Pending>,
}

impl Session {
    pub(super) fn project(&self) -> Result<(PathBuf, String)> {
        let path = Path::new(&self.cwd);
        ensure!(
            self.archived == Some(false)
                && path.is_absolute()
                && path.parent().is_some()
                && !self.cwd.chars().any(char::is_control),
            "项目目录不可用"
        );
        let identity = directory_identity(path)?;
        let canonical = path.canonicalize()?;
        ensure!(
            directory_identity(&canonical)?.object_id == identity.object_id,
            CHANGED
        );
        Ok((canonical, identity.object_id))
    }

    pub(super) fn notification_requests(&self, endpoint: Uuid) -> HashSet<Uuid> {
        if self.runtime_known != true || self.connection_state != "ready" {
            return HashSet::new();
        }
        self.requests
            .as_array()
            .filter(|items| items.len() <= 64)
            .into_iter()
            .flatten()
            .filter_map(Pending::parse)
            .map(|request| Uuid::new_v5(&endpoint, request.native.as_bytes()))
            .collect()
    }

    pub(super) fn matches_runtime(&self, other: &Self) -> bool {
        self.id == other.id
            && self.cwd == other.cwd
            && self.project_id == other.project_id
            && self.model == other.model
            && self.effort == other.effort
            && self.permission_mode == other.permission_mode
            && self.goal == other.goal
            && self.requests == other.requests
            && self.updated_at == other.updated_at
            && self.connection_state == other.connection_state
            && self.status == other.status
            && other.runtime_known == true
    }
}

fn digest(value: impl Serialize) -> Result<[u8; 32]> {
    Ok(Sha256::digest(serde_json::to_vec(&value)?).into())
}

impl Verified {
    pub async fn observe_control(&self, id: &str) -> Result<ControlState> {
        let reader = self.connect().await?;
        self.observe(&reader, id).await
    }

    async fn observe(&self, reader: &Reader<'_>, id: &str) -> Result<ControlState> {
        ensure!(
            self.plugin
                .as_ref()
                .is_some_and(|p| matches!(p.revision, 11 | 12)),
            CHANGED
        );
        let row = reader.target(self.pinned.instance_id, id).await?;
        let (project, directory) = row.project()?;
        let ready = row.connection_state == "ready";
        let active = row.status == "active";
        ensure!(
            row.runtime_known == true
                && (active || row.status == "idle")
                && (ready
                    || (!active
                        && row.connection_state == "detached"
                        && row.capabilities["resume"] == true))
                && row
                    .permission_mode
                    .as_str()
                    .is_some_and(|m| !m.trim().is_empty()),
            CHANGED
        );
        let requests = row.requests.as_array().context(INVALID)?;
        ensure!(
            requests.len() <= 64 && (ready || requests.is_empty()),
            CHANGED
        );
        let mut ids = HashSet::new();
        for request in requests {
            ensure!(
                ids.insert(request["id"].as_str().context(INVALID)?),
                INVALID
            );
        }
        let (account, models) = reader.session_account(&row.id).await?;
        let provider = account["activeId"].as_str().context(CHANGED)?;
        let model = row.model.as_deref().context(CHANGED)?;
        ensure!(
            model
                .split_once('/')
                .is_some_and(|(p, m)| p == provider && !m.trim().is_empty()),
            CHANGED
        );
        let detail = reader.detail(&row.id, None, 4).await?;
        ensure!(
            detail.connected
                && row.matches_runtime(&detail.session)
                && detail.records.len() <= 16384
                && row.project()?.1 == directory,
            CHANGED
        );
        let mut latest = None;
        let mut turn = None;
        for record in &detail.records {
            let event = &record["event"];
            let seq = event["seq"].as_u64().context(INVALID)?;
            ensure!(
                seq <= MAX_SEQUENCE && latest.is_none_or(|last| last < seq),
                INVALID
            );
            latest = Some(seq);
            if matches!(event["type"].as_str(), Some("turn/start" | "turn/end")) {
                turn = Some((seq, event["type"] == "turn/start"));
            }
        }
        // A resume or reload may change the endpoint. A send reservation must
        // still cover the same native history position after a reconnect.
        let step = digest(("deepseek", self.pinned.instance_id, id, &directory, latest))?;
        let account_scope = digest((
            self.pinned.identity()?,
            &self.plugin,
            &self.endpoint,
            id,
            &row.cwd,
            &directory,
            &row.project_id,
            &account["modelCatalogIdentity"],
            &row.permission_mode,
        ))?;
        let owner = digest((account_scope, model, &row.effort))?;
        let catalog_identity = hex::encode(digest((account_scope, &models))?);
        let version = digest((
            owner,
            &catalog_identity,
            step,
            &row.updated_at,
            ready,
            active,
            requests,
            &row.goal,
            &row.capabilities,
        ))?;
        let can_stop = active && turn.is_some_and(|(_, open)| open);
        let can_send = !active
            && requests.is_empty()
            && row.capabilities["queue"] == true
            && (row.goal.is_null()
                || matches!(
                    row.goal["status"].as_str(),
                    Some("paused" | "completed" | "cleared")
                ))
            && (turn.is_some_and(|(_, open)| !open)
                || (latest.is_none() && !detail.history.has_more));
        Ok(ControlState {
            public_id: id.to_owned(),
            summary: row.summary(self.pinned.instance_id),
            sid: row.id,
            owner,
            version,
            ready,
            active,
            can_send,
            supports_images: row.capabilities["attachments"] == true,
            can_stop,
            can_choose_model: can_send && row.capabilities["models"] == true,
            catalog_identity,
            account_scope,
            capabilities: row.capabilities,
            models,
            project,
            directory,
            step,
            turn: turn.map(|(seq, _)| seq),
            pending: requests.iter().filter_map(Pending::parse).collect(),
        })
    }
}

impl ControlState {
    pub fn model_capabilities(&self) -> serde_json::Map<String, Value> {
        let mut capabilities = serde_json::Map::new();
        for key in ["models", "effort", "manualModels", "manualEffort"] {
            capabilities.insert(
                key.to_owned(),
                json!(self.can_choose_model && self.capabilities[key] == true),
            );
        }
        capabilities
    }

    pub fn catalog(&self) -> Value {
        json!({"models":self.models,"currentModel":self.summary["model"],
            "currentEffort":self.summary["effort"], "capabilities":self.model_capabilities(),
            "cache":{"identity":self.catalog_identity}})
    }

    fn validate_model(&self, selection: &Selection) -> Result<()> {
        ensure!(
            self.can_choose_model && selection.model_catalog_identity == self.catalog_identity,
            CHANGED
        );
        let (source, name) = selection.model.split_once('/').context(INVALID)?;
        let current = self.summary["model"].as_str().context(CHANGED)?;
        ensure!(
            current
                .split_once('/')
                .is_some_and(|(provider, _)| provider == source)
                && (1..=128).contains(&source.encode_utf16().count())
                && (1..=256).contains(&name.encode_utf16().count())
                && !selection
                    .model
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace()),
            INVALID
        );
        let offered = self.models.iter().find(|row| row["id"] == selection.model);
        if selection.manual_model {
            ensure!(self.capabilities["manualModels"] == true, CHANGED);
        } else {
            ensure!(offered.is_some(), CHANGED);
        }
        if let Some(effort) = &selection.effort {
            ensure!(
                self.capabilities["effort"] == true
                    && (1..=64).contains(&effort.len())
                    && effort
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                INVALID
            );
            if selection.manual_effort {
                ensure!(self.capabilities["manualEffort"] == true, CHANGED);
            } else {
                ensure!(
                    offered
                        .and_then(|row| row["efforts"].as_array())
                        .is_some_and(|options| options.iter().any(|option| option == effort)),
                    CHANGED
                );
            }
        } else {
            ensure!(!selection.manual_effort, INVALID);
        }
        Ok(())
    }

    pub fn confirms(&self, before: &Self, selection: &Selection) -> bool {
        self.ready
            && self.account_scope == before.account_scope
            && self.can_choose_model
            && self.summary["model"] == selection.model
            && selection
                .effort
                .as_ref()
                .is_none_or(|effort| self.summary["effort"] == *effort)
    }

    pub fn matches_page(&self, page: &Value) -> bool {
        [
            "id",
            "cwd",
            "updatedAt",
            "projectId",
            "model",
            "effort",
            "archived",
        ]
        .iter()
        .all(|key| page[*key] == self.summary[*key])
    }

    pub fn cards(&self, binding: Uuid) -> Vec<Value> {
        self.pending
            .iter()
            .map(|a| {
                json!({
                    "id":Uuid::new_v5(&binding, a.native.as_bytes()),
                    "tool":a.tool,"needsInput":matches!(a.input, Input::Questions { .. }),"input":a.input
                })
            })
            .collect()
    }

    fn pending(&self, binding: Uuid, request: Uuid) -> Result<&Pending> {
        self.pending
            .iter()
            .find(|a| Uuid::new_v5(&binding, a.native.as_bytes()) == request)
            .context(CHANGED)
    }

    pub fn target(&self, binding: Uuid, operation: &Operation) -> Result<[u8; 32]> {
        match operation {
            Operation::Resume => digest(("deepseek:resume", self.version)),
            Operation::Settings(selection) if self.ready => {
                self.validate_model(selection)?;
                digest(("deepseek:settings", self.step))
            }
            Operation::Send(message) if self.ready && self.can_send => {
                ensure!(self.supports_images || message.uploads.is_empty(), CHANGED);
                digest(("deepseek:send", self.step))
            }
            Operation::Stop if self.ready && self.can_stop => {
                digest(("deepseek:stop", &self.public_id, self.turn))
            }
            Operation::Respond {
                request,
                accept,
                answers,
            } if self.ready => {
                let pending = self.pending(binding, *request)?;
                pending.validate(*accept, answers)?;
                digest(("deepseek:respond", pending.native))
            }
            _ => anyhow::bail!(CHANGED),
        }
    }

    pub async fn prepare<'a>(
        &self,
        plugin: &'a Verified,
        binding: Uuid,
        id: Uuid,
        operation: Operation,
    ) -> Result<Prepared<'a>> {
        self.target(binding, &operation)?;
        let command = match operation {
            Operation::Resume => Command {
                action: "resume",
                body: json!({}),
            },
            Operation::Settings(selection) => Command {
                action: "settings",
                body: serde_json::to_value(selection)?,
            },
            Operation::Send(message) => {
                let project = self.project.clone();
                let directory = self.directory.clone();
                tokio::task::spawn_blocking(move || message.command(id, &project, &directory))
                    .await??
            }
            Operation::Stop => Command {
                action: "stop",
                body: json!({}),
            },
            Operation::Respond {
                request,
                accept,
                answers,
            } => Command {
                action: "respond",
                body: json!({
                    "requestId":self.pending(binding, request)?.native,
                    "decision":if accept {"accept"} else {"decline"}, "answers":answers
                }),
            },
        };
        let reader = plugin.connect().await?;
        let current = plugin.observe(&reader, &self.public_id).await?;
        ensure!(current.version == self.version, CHANGED);
        Ok(Prepared {
            reader,
            sid: current.sid,
            command,
        })
    }
}

// Consume the prepared write exactly once, immediately after the gateway's
// final authorization check. Reuse the connection that verified this owner.
pub struct Prepared<'a> {
    reader: Reader<'a>,
    sid: String,
    command: Command,
}

impl Prepared<'_> {
    pub async fn dispatch(self) -> Result<&'static str> {
        self.reader.submit(&self.sid, self.command).await
    }
}
