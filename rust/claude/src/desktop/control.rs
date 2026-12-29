//! A Desktop owner binds an explicit continuation to a signed connection and
//! an existing native session. No operation here can launch or resume a CLI.
use super::{CHANGED, Connector, INVALID, Library, PREFIX, Session, checked_id};
use crate::{approvals::Approvals, control::Command};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

mod management;
#[cfg(test)]
mod tests;
pub use management::ArchiveProof;
use management::{Action, Archive, Fork};
pub(super) use management::{preview_archive, project_anchors};

const UNAVAILABLE: &str = "当前 Claude Desktop 会话未提供此操作";
const NOT_IDLE: &str = "请先在 Claude Desktop 处理运行中的任务和审批";

pub(super) struct Owner {
    generation: Uuid,
    permission: String,
    account: String,
    approvals: Approvals,
}

/// Only this module can form a native mutation. The host reserves a durable
/// receipt before allowing it through the mailbox.
pub struct Change {
    surface: &'static str,
    method: &'static str,
    args: Value,
}

impl Change {
    pub fn into_parts(self) -> (&'static str, &'static str, Value) {
        (self.surface, self.method, self.args)
    }
}

pub struct Control {
    id: String,
    command: Action,
}

impl Control {
    pub fn parse(action: &str, mut value: Value) -> Result<Self> {
        let action = match action {
            "claudeSessionCreate" => "create",
            "claudeSessionResume" => "resume",
            "claudeSessionStatus" => "status",
            "claudeSessionSkills" => "skills",
            "claudeSessionSend" => "send",
            "claudeSessionStop" => "stop",
            "claudeSessionCompact" => "compact",
            "claudeSessionRename" => "rename",
            "claudeSessionArchive" => "archive",
            "claudeSessionFork" => "fork",
            "claudeSessionApprovals" => "approvals",
            "claudeSessionRespond" => "respond",
            "claudeSessionModels" => "models",
            "claudeSessionSettings" => "settings",
            _ => bail!(UNAVAILABLE),
        };
        let fields = value.as_object_mut().context(INVALID)?;
        ensure!(!fields.contains_key("action"), INVALID);
        let id = fields.remove("id").context(INVALID)?;
        let id = checked_id(&id)?;
        let uuid = id.strip_prefix(PREFIX).context(INVALID)?.parse::<Uuid>()?;
        ensure!(id == format!("{PREFIX}{uuid}"), INVALID);
        let command = match action {
            "archive" => Action::Archive(Archive::parse(value)?),
            "fork" => Action::Fork(Fork::parse(value)?),
            _ => {
                fields.insert("action".into(), json!(action));
                let command: Command = serde_json::from_value(value).context(INVALID)?;
                command.validate()?;
                Action::Session(command)
            }
        };
        Ok(Self {
            id: id.into(),
            command,
        })
    }

    pub fn writes(&self) -> bool {
        self.command.write().is_some()
    }

    pub fn operation(&self) -> Option<(&'static str, Uuid)> {
        self.command.write().filter(|(kind, _)| *kind != "resume")
    }

    pub fn fingerprint(&self) -> Result<[u8; 32]> {
        Ok(Sha256::digest(serde_json::to_vec(&(&self.id, &self.command))?).into())
    }

    pub fn creation_result(&self, thread: Uuid, replayed: bool) -> Value {
        json!({"id":format!("{PREFIX}{thread}"), "status":"ready", "replayed":replayed,
            "operationId":self.command.write().map(|(_, operation)|operation)})
    }

    pub fn result(&self, status: &str, replayed: bool) -> Value {
        if let Action::Archive(archive) = &self.command {
            return archive.result(&self.id, status, replayed);
        }
        if status == "accepted"
            && let Action::Session(Command::Rename {
                operation_id,
                owner_generation,
                title,
                ..
            }) = &self.command
        {
            return json!({"id":self.id,"ownerGeneration":owner_generation,"operationId":operation_id,
                "status":"confirmed","result":{"id":self.id,"title":title.trim()},"replayed":replayed});
        }
        json!({"id":self.id,"ownerGeneration":self.command.generation(),
               "operationId":self.command.write().map(|(_, operation)|operation),
               "status":status,"replayed":replayed})
    }
}

fn digest(value: &impl serde::Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

fn profile(scope: Uuid, session: &Session) -> Result<String> {
    digest(&("claude-desktop", scope, session))
}

fn guard(scope: Uuid, session: &Session, row: &Value) -> Result<String> {
    digest(&(
        scope,
        session,
        &row["title"],
        &row["permissionMode"],
        &row["model"],
        &row["effort"],
        &row["effortLevel"],
        &row["lastActivityAt"],
        &row["isArchived"],
        &row["isRunning"],
        &row["turnRunning"],
        &row["lifecycleState"],
        &row["pendingToolPermissions"],
    ))
}

fn running(row: &Value) -> bool {
    row["isRunning"] == true || row["turnRunning"] == true || row["lifecycleState"] == "running"
}

fn eligible(session: &Session, row: &Value) -> bool {
    row["isArchived"] == false
        && !matches!(
            row["lifecycleState"].as_str(),
            Some("archived" | "initializing" | "failed")
        )
        && row["isRunning"].is_boolean()
        && (row.get("turnRunning").is_none() || row["turnRunning"].is_boolean())
        && row["pendingToolPermissions"].is_array()
        && checked_id(&row["permissionMode"]).is_ok()
        && (!session.cwd.is_empty() || (session.surface == "cowork" && !session.folders.is_empty()))
}

pub(super) fn preview(
    scope: Uuid,
    session: &Session,
    row: &Value,
    result: &mut Value,
) -> Result<()> {
    if eligible(session, row) {
        result["capabilities"]["resume"] = json!(true);
        result["profileIdentity"] = json!(profile(scope, session)?);
        result["sessionGuard"] = json!(guard(scope, session, row)?);
    }
    Ok(())
}

fn account(connector: &mut impl Connector) -> Result<Value> {
    let expected = connector.account_kind().context(CHANGED)?.to_owned();
    let account = connector.call("code", "mobileAccount", json!([]))?;
    ensure!(
        account["provider"] == "claude"
            && account["readOnly"] == true
            && account["canManage"] == false
            && account["current"]["kind"] == expected,
        CHANGED
    );
    ensure!(
        account["current"]["kind"] == "official"
            || (account["current"]["kind"] == "api" && account["status"] == "ready"),
        CHANGED
    );
    Ok(account)
}

impl Session {
    fn fresh(&self, connector: &mut impl Connector) -> Result<Value> {
        let row = connector.call(self.surface, "getSession", json!([self.native]))?;
        ensure!(
            Self::parse(self.surface, &row)? == *self && eligible(self, &row),
            CHANGED
        );
        Ok(row)
    }

    fn idle(&self, row: &Value) -> Result<()> {
        ensure!(
            !running(row)
                && row["pendingToolPermissions"]
                    .as_array()
                    .is_some_and(Vec::is_empty),
            NOT_IDLE
        );
        Ok(())
    }

    fn stop_method(&self) -> &'static str {
        if self.surface == "code" {
            "interrupt"
        } else {
            "stop"
        }
    }

    fn status(&self, connector: &impl Connector, row: &Value) -> Value {
        let has = |name| connector.supports(self.surface, name);
        let active = running(row);
        let idle = self.idle(row).is_ok();
        let pending = !row["pendingToolPermissions"].as_array().unwrap().is_empty();
        json!({"status":if pending {"approvalRequired"} else if active {"running"} else {"idle"},
            "capabilities":{"send":idle && has("sendMessage"),"stop":(active||pending) && has(self.stop_method()),
            "rename":idle && has("mobileRename"),"compact":idle && has("getSupportedCommands") && has("sendMessage"),
            "fork":idle && self.surface == "code" && has("mobileFork"),
            "archive":self.can_archive(connector),
            "skills":idle && has("getSupportedCommands") && has("sendMessage"),
            "models":idle && connector.account_kind()==Some("api") && has("setModel"),
            "effort":idle && connector.account_kind()==Some("api") && has("setEffort"),
            "respond":pending && has("respondToToolPermission")}})
    }

    fn message(&self, operation: Uuid, text: &str) -> Value {
        if self.surface == "code" {
            json!([self.native, text, null, null, null, null, null, operation])
        } else {
            json!([self.native, text, null, null, operation])
        }
    }
}

impl Library {
    pub fn create<C: Connector>(
        &mut self,
        connector: &mut C,
        request: &Control,
        submit: impl FnOnce(&mut C, Change) -> Result<Value>,
    ) -> Result<Uuid> {
        if let Action::Fork(fork) = &request.command {
            return self.fork(connector, &request.id, fork, submit);
        }
        let Action::Session(Command::Create {
            profile_identity,
            session_guard,
            text,
            selection,
            ..
        }) = &request.command
        else {
            bail!(INVALID)
        };
        let source = self.sessions.get(&request.id).context(CHANGED)?;
        let surface = source.surface;
        ensure!(connector.supports(surface, "start"), UNAVAILABLE);
        let current = account(connector)?;
        let row = source.fresh(connector)?;
        ensure!(
            profile(self.scope, source)? == *profile_identity
                && guard(self.scope, source, &row)? == *session_guard,
            CHANGED
        );
        let mut options = json!({"message":text});
        if surface == "code" {
            ensure!(!source.cwd.is_empty(), CHANGED);
            options["cwd"] = json!(source.cwd);
            options["useWorktree"] = json!(false);
            options["generateTitleViaCli"] = json!(true);
        } else {
            ensure!(!source.folders.is_empty(), CHANGED);
            options["userSelectedFolders"] = json!(source.folders);
        }
        if let Some(selection) = selection {
            ensure!(
                connector.account_kind() == Some("api"),
                "请先核对 Claude Desktop 模型所属的接入"
            );
            let owner = self.owners.get(&request.id).context(CHANGED)?;
            ensure!(
                owner.account == digest(&current["current"])?
                    && row["permissionMode"] == owner.permission,
                CHANGED
            );
            validate_selection(&catalog(source, owner, &current, &row)?, selection)?;
            options["model"] = json!(selection.model);
            if let Some(level) = &selection.effort {
                options["effort"] = json!(level);
            }
        }
        let result = submit(
            connector,
            Change {
                surface,
                method: "start",
                args: json!([options]),
            },
        )?;
        let native = checked_id(&result["sessionId"])?;
        ensure!(
            !self
                .sessions
                .values()
                .any(|known| known.surface == surface && known.native == native),
            CHANGED
        );
        let row = connector.call(surface, "getSession", json!([native]))?;
        let child = Session::parse(surface, &row)?;
        ensure!(
            child.native == native && row["isArchived"] == false,
            CHANGED
        );
        if surface == "code" {
            ensure!(child.cwd == source.cwd, CHANGED);
        } else {
            ensure!(child.folders == source.folders, CHANGED);
        }
        if let Some(selection) = selection {
            ensure!(
                row["model"] == selection.model
                    && selection
                        .effort
                        .as_ref()
                        .is_none_or(|level| effort(&row) == level),
                CHANGED
            );
        }
        let thread = Uuid::new_v5(&self.scope, &serde_json::to_vec(&child)?);
        self.sessions.insert(format!("{PREFIX}{thread}"), child);
        Ok(thread)
    }

    // The receipt key survives reconnection, but the fingerprint includes the
    // old generation. A delayed retry cannot submit against a replacement owner.
    pub fn receipt_key(&self, request: &Control) -> Result<Uuid> {
        let session = self.sessions.get(&request.id).context(CHANGED)?;
        receipt_key(session.surface, &session.native)
    }

    pub fn control<C: Connector>(
        &mut self,
        connector: &mut C,
        request: Control,
        mut submit: impl FnMut(&mut C, Change) -> Result<Value>,
    ) -> Result<Value> {
        let Control {
            id,
            command: Action::Session(command),
        } = request
        else {
            bail!(INVALID)
        };
        let session = self.sessions.get(&id).context(CHANGED)?;
        let scope = self.scope;
        if let Some(generation) = command.generation() {
            ensure!(
                self.owners
                    .get(&id)
                    .is_some_and(|owner| owner.generation == generation),
                CHANGED
            );
        }
        let current = account(connector).inspect_err(|_| {
            self.owners.remove(&id);
        })?;
        let account = digest(&current["current"])?;
        let row = session.fresh(connector).inspect_err(|_| {
            self.owners.remove(&id);
        })?;
        let permission = checked_id(&row["permissionMode"])?;
        if self
            .owners
            .get(&id)
            .is_some_and(|owner| owner.account != account || owner.permission != permission)
        {
            self.owners.remove(&id);
            bail!(CHANGED);
        }
        let current_guard = guard(scope, session, &row)?;
        if let Command::Resume {
            profile_identity,
            session_guard,
            operation_id,
        } = &command
        {
            ensure!(
                *profile_identity == profile(scope, session)? && *session_guard == current_guard,
                CHANGED
            );
            let owner = self.owners.entry(id.clone()).or_insert_with(|| Owner {
                generation: Uuid::new_v4(),
                permission: permission.into(),
                account,
                approvals: Approvals::default(),
            });
            return Ok(
                json!({"id":id,"ownerGeneration":owner.generation,"operationId":operation_id,
                "status":"ready","sessionGuard":current_guard,"state":session.status(connector,&row)}),
            );
        }
        let owner = self.owners.get_mut(&id).context(CHANGED)?;
        let operation = command.write().map(|(_, op)| op);
        let pending = row["pendingToolPermissions"].as_array().context(INVALID)?;
        if !matches!(command, Command::Stop { .. }) && !owner.approvals.refresh_desktop(pending) {
            self.owners.remove(&id);
            bail!(CHANGED);
        }
        let mut change = |connector: &mut C, method: &'static str, args: Value| -> Result<Value> {
            ensure!(connector.supports(session.surface, method), UNAVAILABLE);
            submit(
                connector,
                Change {
                    surface: session.surface,
                    method,
                    args,
                },
            )
        };
        let native = &session.native;
        let skills = |connector: &mut C| {
            session.idle(&row)?;
            ensure!(
                connector.supports(session.surface, "getSupportedCommands"),
                UNAVAILABLE
            );
            let commands = connector.call(
                session.surface,
                "getSupportedCommands",
                json!([{"sessionId":native}]),
            )?;
            let available = crate::skills::catalog(&commands, true).context(UNAVAILABLE)?;
            ensure!(
                guard(scope, session, &session.fresh(connector)?)? == current_guard,
                CHANGED
            );
            ensure!(
                digest(&self::account(connector)?["current"])? == account,
                CHANGED
            );
            Ok::<_, anyhow::Error>(available)
        };
        let reply = match command {
            Command::Skills { .. } => {
                return Ok(
                    json!({"id":id,"ownerGeneration":owner.generation,"skills":skills(connector)?}),
                );
            }
            Command::Status { .. } => {
                let mut state = session.status(connector, &row);
                state["id"] = json!(id);
                state["sessionGuard"] = json!(current_guard);
                state["ownerGeneration"] = json!(owner.generation);
                return Ok(state);
            }
            Command::Approvals { .. } => {
                return Ok(json!({"id":id,"ownerGeneration":owner.generation,
                "requests":owner.approvals.snapshot()}));
            }
            Command::Respond { response, .. } => {
                ensure!(
                    connector.supports(session.surface, "respondToToolPermission"),
                    UNAVAILABLE
                );
                // The native method is scoped to the surface, not the session.
                // An ambiguous id must not authorize a request on another row.
                let all = connector.call("code", "mobileList", json!([]))?;
                let siblings = all[session.surface].as_array().context(CHANGED)?;
                ensure!(
                    siblings
                        .iter()
                        .filter(|row| row["sessionId"] == *native)
                        .count()
                        == 1,
                    CHANGED
                );
                let fresh = session.fresh(connector)?;
                ensure!(guard(scope, session, &fresh)? == current_guard, CHANGED);
                let args = owner
                    .approvals
                    .desktop_response(response)
                    .context("审批请求已变化或回答无效")?;
                for sibling in siblings.iter().filter(|row| row["sessionId"] != *native) {
                    if let Some(requests) = sibling.get("pendingToolPermissions") {
                        let requests = requests.as_array().context(CHANGED)?;
                        ensure!(
                            requests.iter().all(|item| item["requestId"] != args[0]),
                            CHANGED
                        );
                    }
                }
                change(connector, "respondToToolPermission", args)?
            }
            Command::Stop { .. } => {
                ensure!(
                    running(&row) || !pending.is_empty(),
                    "Claude Desktop 当前没有可停止的任务"
                );
                change(connector, session.stop_method(), json!([native]))?
            }
            Command::Send {
                operation_id,
                text,
                plugins,
                ..
            } => {
                session.idle(&row)?;
                let text = match plugins.first() {
                    Some(name) => crate::skills::invocation(&skills(connector)?, name, &text)
                        .context(UNAVAILABLE)?,
                    None => text,
                };
                change(
                    connector,
                    "sendMessage",
                    session.message(operation_id, &text),
                )?
            }
            Command::Rename {
                session_guard,
                title,
                ..
            } => {
                session.idle(&row)?;
                ensure!(session_guard == current_guard, CHANGED);
                let title = title.trim();
                let reply = change(connector, "mobileRename", json!([native,{"title":title}]))?;
                ensure!(
                    reply["status"] == "confirmed"
                        && reply["result"] == json!({"id":native,"title":title}),
                    CHANGED
                );
                return Ok(
                    json!({"id":id,"operationId":operation,"ownerGeneration":owner.generation,
                    "status":"confirmed","result":{"id":id,"title":title},"replayed":false}),
                );
            }
            Command::Compact {
                operation_id,
                session_guard,
                ..
            } => {
                session.idle(&row)?;
                ensure!(session_guard == current_guard, CHANGED);
                let commands = connector.call(
                    session.surface,
                    "getSupportedCommands",
                    json!([{"sessionId":native}]),
                )?;
                ensure!(has_compact(&commands), UNAVAILABLE);
                ensure!(
                    guard(scope, session, &session.fresh(connector)?)? == current_guard,
                    CHANGED
                );
                change(
                    connector,
                    "sendMessage",
                    session.message(operation_id, "/compact"),
                )?
            }
            Command::Models { operation_id, .. } => {
                let mut result = catalog(session, owner, &current, &row)?;
                result["id"] = json!(id);
                result["operationId"] = json!(operation_id);
                result["ownerGeneration"] = json!(owner.generation);
                return Ok(result);
            }
            Command::Settings { selection, .. } => {
                // Official mode identifies a deployment type only. A selector
                // alone cannot authorize a change for a particular login.
                ensure!(
                    connector.account_kind() == Some("api"),
                    "请先核对 Claude Desktop 模型所属的接入"
                );
                session.idle(&row)?;
                let catalog = catalog(session, owner, &current, &row)?;
                validate_selection(&catalog, &selection)?;
                ensure!(
                    connector.supports(session.surface, "setModel")
                        && (selection.effort.is_none()
                            || connector.supports(session.surface, "setEffort")),
                    UNAVAILABLE
                );
                let mut observed = row;
                if observed["model"] != selection.model {
                    let reply = change(connector, "setModel", json!([native, selection.model]))?;
                    ensure!(!rejected(&reply), CHANGED);
                    observed = session.fresh(connector)?;
                    ensure!(
                        observed["model"] == selection.model
                            && observed["permissionMode"] == owner.permission,
                        CHANGED
                    );
                }
                if let Some(level) = &selection.effort
                    && effort(&observed) != level.as_str()
                {
                    session.idle(&observed)?;
                    let reply = change(connector, "setEffort", json!([native, level]))?;
                    ensure!(!rejected(&reply), CHANGED);
                    observed = session.fresh(connector)?;
                    ensure!(
                        observed["model"] == selection.model
                            && observed["permissionMode"] == owner.permission
                            && effort(&observed) == level.as_str(),
                        CHANGED
                    );
                }
                json!(true)
            }
            _ => bail!(UNAVAILABLE),
        };
        Ok(
            json!({"id":id,"operationId":operation,"ownerGeneration":owner.generation,
            "status":if rejected(&reply){"rejected"}else{"accepted"},"replayed":false}),
        )
    }
}

fn receipt_key(surface: &str, native: &str) -> Result<Uuid> {
    let key = serde_json::to_vec(&("bridge:claude-desktop", surface, native))?;
    Ok(Uuid::new_v5(&Uuid::NAMESPACE_URL, &key))
}

fn has_compact(commands: &Value) -> bool {
    let Some(rows) = commands.as_array() else {
        return false;
    };
    let mut found = rows.iter().filter(|row| row["name"] == "compact");
    let Some(row) = found.next() else {
        return false;
    };
    found.next().is_none()
        && row["userInvocable"] == true
        && (row["builtin"] == true
            || (row.get("builtin").is_none()
                && row["description"] == "Free up context by summarizing the conversation so far"
                && row["argumentHint"] == "<optional custom summarization instructions>"))
}

fn rejected(value: &Value) -> bool {
    value == false
        || ["ok", "delivered", "dispatched", "applied"]
            .iter()
            .any(|field| value[*field] == false)
}

fn effort(row: &Value) -> &str {
    row["effort"]
        .as_str()
        .or_else(|| row["effortLevel"].as_str())
        .unwrap_or_default()
}

fn catalog(session: &Session, owner: &Owner, current: &Value, row: &Value) -> Result<Value> {
    let groups = current["groups"].as_array().context(UNAVAILABLE)?;
    let mut matches = groups.iter().filter(|v| v["surface"] == session.surface);
    let group = matches.next().context(UNAVAILABLE)?;
    ensure!(
        matches.next().is_none() && group["source"] == "desktop-catalog",
        UNAVAILABLE
    );
    let models = super::project_models(group)?;
    let identity = digest(&(
        owner.generation,
        &owner.account,
        session,
        &models,
        &row["model"],
        effort(row),
    ))?;
    Ok(
        json!({"status":"ready","models":models,"currentModel":row["model"].as_str(),"currentEffort":effort(row),
        "cache":{"state":"live","identity":identity}}),
    )
}

fn validate_selection(catalog: &Value, selection: &bridge_domain::CreationSelection) -> Result<()> {
    ensure!(
        !selection.manual_model
            && !selection.manual_effort
            && catalog["cache"]["identity"] == selection.model_catalog_identity,
        CHANGED
    );
    let models = catalog["models"].as_array().context(INVALID)?;
    let mut rows = models.iter().filter(|row| row["id"] == selection.model);
    let model = rows.next().context(UNAVAILABLE)?;
    ensure!(rows.next().is_none(), INVALID);
    if let Some(level) = &selection.effort {
        ensure!(
            model["efforts"]
                .as_array()
                .is_some_and(|values| values.iter().any(|item| item == level)),
            UNAVAILABLE
        );
    }
    Ok(())
}
