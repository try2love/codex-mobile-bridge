//! Re-derive the native id and permissible operation from a fresh top-level
//! session. An account panel, a history id or an agent child is not a writer.
use super::{CHANGED, INVALID, MAX_SEQUENCE, Session, Verified, connection::Reader};
use crate::workspace::{ReferenceInput, append_mentions, resolve_references};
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

mod fork;
mod modes;
mod permissions;
mod prediction;
mod skills;
mod tasks;
pub use modes::{ExpectedGoal, GoalChange, Mode};
pub(super) use permissions::PermissionCatalog;
pub(super) use skills::SkillCatalog;
pub(super) use tasks::TaskList;

#[derive(Serialize)]
pub enum Operation {
    Resume,
    Send(Message),
    Goal(GoalChange),
    Compact,
    Rename(String),
    Archive {
        archived: bool,
    },
    StopTask(Uuid),
    Settings(Selection),
    Access {
        mode: String,
        revision: String,
        confirmed: bool,
    },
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

pub use bridge_domain::CreationSelection as Selection;

#[derive(Serialize)]
pub struct Message {
    text: String,
    mode: Option<Mode>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skills: Vec<String>,
    references: Vec<ReferenceInput>,
    uploads: Vec<UploadedAttachment>,
    // Only the digest-checked metadata belongs in the receipt fingerprint.
    #[serde(skip)]
    images: Vec<Value>,
}

impl Message {
    pub fn new(
        text: String,
        references: Vec<ReferenceInput>,
        mode: Option<Mode>,
        skills: Vec<String>,
    ) -> Self {
        Self {
            text,
            mode,
            skills,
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
            append_mentions(&mut text, files).map_err(|_| anyhow::anyhow!(INVALID))?;
        }
        ensure!(!text.trim().is_empty() || !self.images.is_empty(), INVALID);
        let mut body = json!({"id":id,"text":text,"mode":"send"});
        if !self.skills.is_empty() {
            body["plugins"] = json!(self.skills);
        }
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

mod projects;
pub use projects::WorkspaceMembership;

pub struct ControlState {
    public_id: String,
    summary: Value,
    sid: String,
    pub owner: [u8; 32],
    pub version: [u8; 32],
    pub archived: bool,
    pub ready: bool,
    pub active: bool,
    pub can_send: bool,
    pub supports_images: bool,
    pub can_stop: bool,
    pub can_choose_model: bool,
    pub catalog_identity: String,
    account_identity: String,
    pub account_scope: [u8; 32],
    // Excludes the membership itself and the transient connection generation.
    // A project change must preserve this identity even across receipt recovery.
    project_owner: [u8; 32],
    source: [u8; 32],
    permission: String,
    permission_label: Option<String>,
    mode: Mode,
    goal: Option<ExpectedGoal>,
    idle: bool,
    capabilities: Value,
    models: Vec<Value>,
    project: PathBuf,
    directory: String,
    step: [u8; 32],
    turn: Option<u64>,
    pending: Vec<Pending>,
    prediction: Option<prediction::Source>,
}

impl Session {
    pub(super) fn project(&self) -> Result<(PathBuf, String)> {
        ensure!(self.archived == Some(false), CHANGED);
        self.verified_directory()
    }

    fn verified_directory(&self) -> Result<(PathBuf, String)> {
        let path = Path::new(&self.cwd);
        ensure!(
            path.is_absolute()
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
            && self.title == other.title
            && self.cwd == other.cwd
            && self.project_id == other.project_id
            && self.model == other.model
            && self.effort == other.effort
            && self.permission_mode == other.permission_mode
            && self.permission_label == other.permission_label
            && self.goal == other.goal
            && self.collaboration_mode == other.collaboration_mode
            && self.capabilities == other.capabilities
            && self.requests == other.requests
            && self.updated_at == other.updated_at
            && self.open_turn_start_seq == other.open_turn_start_seq
            && self.connection_state == other.connection_state
            && self.status == other.status
            && other.runtime_known == true
    }
}

pub(super) fn digest(value: impl Serialize) -> Result<[u8; 32]> {
    Ok(Sha256::digest(serde_json::to_vec(&value)?).into())
}

impl Verified {
    pub async fn observe_control(&self, id: &str) -> Result<ControlState> {
        let reader = self.connect().await?;
        self.observe(&reader, id).await
    }

    async fn observe(&self, reader: &Reader<'_>, id: &str) -> Result<ControlState> {
        let row = reader.target(self.pinned.instance_id, id).await?;
        let archived = row.archived.context(CHANGED)?;
        let (project, directory) = row.verified_directory()?;
        let mode = serde_json::from_value(row.collaboration_mode.clone())?;
        let goal = ExpectedGoal::read(&row.goal)?;
        let ready = row.connection_state == "ready";
        let active = row.status == "active";
        let permission = permissions::selection(&row.permission_mode).context(CHANGED)?;
        ensure!(
            row.runtime_known == true
                && (active || row.status == "idle")
                && (ready
                    || (!active
                        && row.connection_state == "detached"
                        && row.capabilities["resume"] == true)),
            CHANGED
        );
        let requests = row.requests.as_array().context(INVALID)?;
        ensure!(
            requests.len() <= 64
                && (ready || requests.is_empty())
                && (!archived || (!active && requests.is_empty())),
            CHANGED
        );
        let mut ids = HashSet::new();
        for request in requests {
            ensure!(
                ids.insert(request["id"].as_str().context(INVALID)?),
                INVALID
            );
        }
        let (account, models) = reader.active_models(Some(&row.id)).await?;
        let provider = account["activeId"].as_str().context(CHANGED)?;
        let model = row.model.as_deref().context(CHANGED)?;
        ensure!(
            model
                .split_once('/')
                .is_some_and(|(p, m)| p == provider && !m.trim().is_empty()),
            CHANGED
        );
        let predictions = !archived
            && ready
            && !active
            && requests.is_empty()
            && row.collaboration_mode == "default"
            && row.capabilities["standaloneSuggestions"] == true;
        let limit = if predictions { 8 } else { 4 };
        let detail = reader.detail(&row.id, None, limit).await?;
        ensure!(
            detail.connected
                && row.matches_runtime(&detail.session)
                && detail.records.len() <= 16384
                && row.verified_directory()?.1 == directory,
            CHANGED
        );
        let mut latest = None;
        let mut boundary = None;
        for record in &detail.records {
            let event = &record["event"];
            let seq = event["seq"].as_u64().context(INVALID)?;
            ensure!(
                seq <= MAX_SEQUENCE && latest.is_none_or(|last| last < seq),
                INVALID
            );
            latest = Some(seq);
            if matches!(event["type"].as_str(), Some("turn/start" | "turn/end")) {
                boundary = Some((seq, event["type"] == "turn/start"));
            }
        }
        // A resume or reload may change the endpoint. A send reservation must
        // still cover the same native history position after a reconnect.
        let step = digest(("deepseek", self.pinned.instance_id, id, &directory, latest))?;
        let account_identity = account["modelCatalogIdentity"]
            .as_str()
            .context(CHANGED)?
            .to_owned();
        let source = digest((
            self.pinned.identity()?,
            &self.plugin,
            &self.endpoint,
            id,
            &row.cwd,
            &directory,
            &row.project_id,
            &account_identity,
        ))?;
        let account_scope = digest((source, permission))?;
        let project_owner = digest((
            self.pinned.identity()?,
            id,
            &row.cwd,
            &directory,
            provider,
            &account["accounts"],
            model,
            &row.effort,
            permission,
        ))?;
        let owner = digest((account_scope, model, &row.effort))?;
        let catalog_identity = hex::encode(digest((account_scope, &models))?);
        let version = digest((
            owner,
            &catalog_identity,
            step,
            &row.title,
            &row.updated_at,
            archived,
            ready,
            active,
            row.open_turn_start_seq,
            requests,
            mode,
            &row.goal,
            &row.capabilities,
        ))?;
        // The current turn may span more messages than this bounded page.
        // An omitted start is valid only if it precedes the entire visible page.
        let can_stop = active
            && row.open_turn_start_seq.is_some_and(|start| match boundary {
                Some((seq, open)) => open && start == seq,
                None => {
                    detail.history.has_more
                        && detail
                            .records
                            .first()
                            .and_then(|record| record["event"]["seq"].as_u64())
                            .is_some_and(|first| start < first)
                }
            });
        let idle = !active
            && row.open_turn_start_seq.is_none()
            && requests.is_empty()
            && (boundary.is_some_and(|(_, open)| !open)
                || (latest.is_none() && !detail.history.has_more));
        let can_send = !archived
            && idle
            && row.capabilities["queue"] == true
            && goal.as_ref().is_none_or(ExpectedGoal::allows_send);
        let prediction = if predictions && can_send {
            prediction::Source::recent(&detail, latest)
        } else {
            None
        };
        Ok(ControlState {
            mode,
            goal,
            idle,
            prediction,
            public_id: id.to_owned(),
            summary: row.summary(self.pinned.instance_id),
            sid: row.id,
            owner,
            version,
            archived,
            ready: ready && !archived,
            active,
            can_send,
            supports_images: row.capabilities["attachments"] == true,
            can_stop,
            can_choose_model: can_send && row.capabilities["models"] == true,
            catalog_identity,
            account_identity,
            account_scope,
            project_owner,
            source,
            permission: permission.to_owned(),
            permission_label: permissions::selection(&row.permission_label).map(str::to_owned),
            capabilities: row.capabilities,
            models,
            project,
            directory,
            step,
            turn: if active {
                row.open_turn_start_seq
            } else {
                boundary.map(|(seq, _)| seq)
            },
            pending: requests.iter().filter_map(Pending::parse).collect(),
        })
    }
}

impl ControlState {
    pub fn can_compact(&self) -> bool {
        self.ready
            && self.idle
            && self.goal.as_ref().is_none_or(ExpectedGoal::allows_send)
            && self.capabilities["compactSupported"] == true
            && self.capabilities["compact"] == true
    }

    pub fn can_rename(&self) -> bool {
        self.ready && self.idle && self.capabilities["rename"] == true
    }

    fn can_archive(&self) -> bool {
        self.ready
            && (self.idle || self.can_stop)
            && self.capabilities["archive"] == true
            && self.capabilities["stopBeforeArchive"] == true
    }

    pub fn can_unarchive(&self) -> bool {
        self.archived
            && self.capabilities["unarchive"] == true
            && self.capabilities["stopBeforeArchive"] == true
    }

    pub fn confirms_archive(&self, before: &Self, archived: bool) -> bool {
        self.owner == before.owner && self.archived == archived && !self.active
    }

    pub fn project_maintenance(&self, meta: &mut Value) {
        let capabilities = &mut meta["capabilities"];
        capabilities["compactSupported"] = json!(self.capabilities["compactSupported"] == true);
        capabilities["compact"] = json!(self.can_compact());
        capabilities["rename"] = json!(self.can_rename());
        capabilities["archive"] = json!(self.can_archive());
        capabilities["fork"] = json!(self.can_fork());
        capabilities["tasks"] = json!(self.supports_tasks());
    }

    pub fn confirms_title(&self, before: &Self, title: &str) -> bool {
        self.owner == before.owner && self.ready && self.summary["title"] == title
    }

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
        let current = self.summary["model"].as_str().context(CHANGED)?;
        let (provider, _) = current.split_once('/').context(CHANGED)?;
        validate_selection(selection, provider, &self.models, &self.capabilities)
    }
}

pub(super) fn validate_selection(
    selection: &Selection,
    provider: &str,
    models: &[Value],
    capabilities: &Value,
) -> Result<()> {
    let (source, name) = selection.model.split_once('/').context(INVALID)?;
    ensure!(
        provider == source
            && (1..=128).contains(&source.encode_utf16().count())
            && (1..=256).contains(&name.encode_utf16().count())
            && !selection
                .model
                .chars()
                .any(|c| c.is_control() || c.is_whitespace()),
        INVALID
    );
    let offered = models.iter().find(|row| row["id"] == selection.model);
    if selection.manual_model {
        ensure!(capabilities["manualModels"] == true, CHANGED);
    } else {
        ensure!(offered.is_some(), CHANGED);
    }
    if let Some(effort) = &selection.effort {
        ensure!(
            capabilities["effort"] == true
                && (1..=64).contains(&effort.len())
                && effort
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            INVALID
        );
        if selection.manual_effort {
            ensure!(capabilities["manualEffort"] == true, CHANGED);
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

impl ControlState {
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
            "title",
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
        ensure!(
            self.archived == matches!(operation, Operation::Archive { archived: false }),
            CHANGED
        );
        match operation {
            Operation::Archive { archived } => {
                ensure!(
                    if *archived {
                        self.can_archive()
                    } else {
                        self.can_unarchive()
                    },
                    CHANGED
                );
                // Stopping the agent may append events or replace the endpoint. A lost
                // reply must still reserve this direction across a reconnect.
                digest(("deepseek:archive", &self.public_id, archived))
            }
            Operation::Resume => digest(("deepseek:resume", self.version)),
            Operation::Compact if self.can_compact() => digest(("deepseek:compact", self.step)),
            Operation::Rename(title) if self.can_rename() => {
                ensure!(valid_title(title), INVALID);
                digest(("deepseek:rename", self.step, &self.summary["title"]))
            }
            Operation::StopTask(task) if self.supports_tasks() && !task.is_nil() => {
                digest(("deepseek:stop-task", &self.public_id, task))
            }
            Operation::Settings(selection) if self.ready => {
                self.validate_model(selection)?;
                digest(("deepseek:settings", self.step))
            }
            Operation::Access { mode, revision, .. } if self.can_select_permission() => {
                ensure!(mode != &self.permission && revision.len() == 64, CHANGED);
                digest(("deepseek:access", self.step, self.owner))
            }
            Operation::Send(message) if self.ready && self.can_send => {
                self.validate_skill_selection(&message.skills)?;
                ensure!(self.supports_images || message.uploads.is_empty(), CHANGED);
                ensure!(
                    message.mode != Some(Mode::Plan) || self.capabilities["plan"] == true,
                    CHANGED
                );
                digest(("deepseek:send", self.step))
            }
            Operation::Goal(change) if self.ready => {
                self.validate_goal(change)?;
                digest(("deepseek:goal", self.step, &self.goal))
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
        &'a self,
        plugin: &'a Verified,
        binding: Uuid,
        id: Uuid,
        operation: Operation,
    ) -> Result<Prepared<'a>> {
        self.target(binding, &operation)?;
        let switch = self.switch_for(&operation)?;
        let reader = plugin.connect().await?;
        let command = match operation {
            Operation::Resume => Command {
                action: "resume",
                body: json!({}),
            },
            Operation::Compact => Command {
                action: "compact",
                body: json!({}),
            },
            Operation::Rename(title) => Command {
                action: "rename",
                body: json!({"title":title}),
            },
            Operation::Archive { archived } => Command {
                action: "archive",
                body: json!({"archived":archived,"disconnect":archived,
                    "expectedTurnStartSeq":self.turn.filter(|_| self.active)}),
            },
            Operation::StopTask(task) => self.stop_task(&reader, task).await?,
            Operation::Settings(selection) => Command {
                action: "settings",
                body: serde_json::to_value(selection)?,
            },
            Operation::Access {
                mode,
                revision,
                confirmed,
            } => {
                self.permission_command(&reader, mode, revision, confirmed)
                    .await?
            }
            Operation::Goal(change) => Command {
                action: "goal",
                body: serde_json::to_value(change)?,
            },
            Operation::Send(message) => {
                if !message.skills.is_empty() {
                    reader
                        .skills(&self.sid, false)
                        .await?
                        .require(&message.skills)?;
                }
                let project = self.project.clone();
                let directory = self.directory.clone();
                tokio::task::spawn_blocking(move || message.command(id, &project, &directory))
                    .await??
            }
            Operation::Stop => Command {
                action: "stop",
                body: json!({"expectedTurnStartSeq":self.turn.context(CHANGED)?}),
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
        let current = plugin.observe(&reader, &self.public_id).await?;
        ensure!(current.version == self.version, CHANGED);
        Ok(Prepared {
            before: self,
            plugin,
            switch,
            reader,
            sid: current.sid,
            command,
        })
    }
}

pub(super) fn valid_title(title: &str) -> bool {
    (1..=120).contains(&title.chars().count())
        && title.split_whitespace().collect::<Vec<_>>().join(" ") == title
        && !title.chars().any(|c| {
            c.is_control()
                || matches!(c,
            '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' |
            '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
        })
}

// Consume the prepared write exactly once, immediately after the gateway's
// final authorization check. Reuse the connection that verified this owner.
pub struct Prepared<'a> {
    before: &'a ControlState,
    plugin: &'a Verified,
    switch: Option<Mode>,
    reader: Reader<'a>,
    sid: String,
    command: Command,
}

impl Prepared<'_> {
    pub async fn dispatch(self, authorized: impl Fn() -> bool) -> Result<&'static str> {
        if let Some(mode) = self.switch {
            self.reader
                .submit(
                    &self.sid,
                    Command {
                        action: "work-mode",
                        body: json!({"mode":mode}),
                    },
                )
                .await?;
            let current = self
                .plugin
                .observe(&self.reader, &self.before.public_id)
                .await?;
            ensure!(
                current.confirmed_mode(self.before, mode) && authorized(),
                CHANGED
            );
        }
        self.reader.submit(&self.sid, self.command).await
    }
}
