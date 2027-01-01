//! Opening history never attaches. The original Continue action opts one login
//! and one native conversation into observation and explicitly scoped writes.
pub(in crate::api) mod attachments;
mod follow_up;
pub(in crate::api) mod side_chat;
mod writes;
use super::{Failure, Gateway, Shared, disabled, error, unavailable, valid_id};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_domain::AntigravityModel;
use bridge_providers::antigravity::{
    Commands, CompletionProbe, NativeSession, Observation, PreparedMessage, SideChat, WorkMode,
    needs_commands,
};
pub(in crate::api) use follow_up::{access_options, queue_action, set_access};
pub(crate) use follow_up::{hook, hook_result};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

struct Binding {
    id: Uuid,
    generation: Uuid,
    login: String,
    session: String,
    account: String,
    native: NativeSession,
    sides: Mutex<Vec<SideChat>>,
    completion: tokio::sync::Mutex<Option<CachedCompletion>>,
    project: Option<bridge_platform::LocalDirectoryIdentity>,
    created: Instant,
}

struct CachedCompletion {
    probe: CompletionProbe,
    run: [u8; 32],
    end: Option<i64>,
    checked: Instant,
}

#[derive(Default)]
pub(crate) struct Controls {
    sessions: Mutex<VecDeque<Arc<Binding>>>,
    pub(super) accounts: Arc<tokio::sync::Mutex<Option<super::Accounts>>>,
    writes: writes::Writes,
    hooks: follow_up::Hooks,
    // An explicit disable drains dispatched native requests before retiring
    // the registration. Stop does not wait on a pending approval RPC.
    pub(in crate::api) dispatch: tokio::sync::RwLock<()>,
}

impl Controls {
    fn find(&self, generation: Uuid, login: &str, session: &str) -> Option<Arc<Binding>> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|b| b.created.elapsed() < Duration::from_secs(3600));
        sessions
            .iter()
            .find(|b| b.generation == generation && b.login == login && b.session == session)
            .cloned()
    }

    fn insert(&self, binding: Binding) {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|b| b.login != binding.login || b.session != binding.session);
        if sessions.len() >= 64 {
            sessions.pop_front();
        }
        sessions.push_back(Arc::new(binding));
    }

    fn retire(&self, binding: &Binding) {
        self.sessions.lock().unwrap().retain(|b| b.id != binding.id);
    }

    pub(crate) fn clear(&self) {
        self.sessions.lock().unwrap().clear();
    }
}

pub(super) async fn discover(
    service: &Gateway,
    generation: Uuid,
    login: &str,
    session: &str,
) -> Result<NativeSession, Failure> {
    let side = service
        .antigravity_controls
        .side(generation, login, session);
    let session = session.to_owned();
    service
        .antigravity
        .read(generation, move |store| {
            store
                .with_side_chat(side)
                .native_session(&session, None)
                .map_err(|_| Failure::NativeUnavailable)
        })
        .await
}

impl Binding {
    async fn last_completion(&self, service: &Gateway, probe: CompletionProbe) -> Option<i64> {
        let mut cache = self.completion.lock().await;
        let state = self.fresh(service).await.ok()?;
        if !probe.matches(&state) {
            *cache = None;
            return None;
        }
        let run = state.stop_target(&self.account);
        if let Some(item) = cache.as_ref()
            && item.probe == probe
            && item.run == run
            && (item.end.is_some() || item.checked.elapsed() < Duration::from_secs(10))
        {
            return item.end;
        }
        let end = self.native.last_completion(&probe, &state).await.ok();
        let current = self.fresh(service).await.ok()?;
        if !probe.matches(&current) || current.stop_target(&self.account) != run {
            return None;
        }
        *cache = Some(CachedCompletion {
            probe,
            run,
            end,
            checked: Instant::now(),
        });
        end
    }

    fn current(&self, service: &Gateway) -> bool {
        service.antigravity.active(self.generation)
            && service
                .antigravity_controls
                .find(self.generation, &self.login, &self.session)
                .is_some_and(|current| current.id == self.id)
    }

    async fn verify(&self, service: &Gateway) -> Result<()> {
        let native = discover(service, self.generation, &self.login, &self.session)
            .await
            .map_err(|_| anyhow::anyhow!("服务不可用"))?;
        ensure!(self.native == native && self.current(service));
        Ok(())
    }

    async fn fresh(&self, service: &Gateway) -> Result<Observation> {
        self.verify(service).await?;
        ensure!(self.native.account_identity().await? == self.account);
        self.verify(service).await?;
        let state = self.native.observe().await?;
        self.verify(service).await?;
        *self.sides.lock().unwrap() = state.side_chats.clone().unwrap_or_default();
        Ok(state)
    }

    async fn selection(&self, service: &Gateway) -> Result<Option<AntigravityModel>> {
        let journal = service.receipts.clone();
        let account = self.account.clone();
        let session = self.session.clone();
        tokio::task::spawn_blocking(move || journal.antigravity_model(&account, &session)).await?
    }

    async fn commands(
        &self,
        service: &Gateway,
        selection: Option<&AntigravityModel>,
    ) -> Result<Commands> {
        self.verify(service).await?;
        let model = if let Some(selected) = selection {
            let live = self
                .native
                .resolve_model(&self.account, &selected.model, &selected.effort)
                .await?;
            ensure!(&live == selected);
            Some(live.native)
        } else {
            let catalog = self.native.catalog().await?;
            ensure!(catalog["cache"]["identity"] == self.account);
            let rows = catalog["models"].as_array().context("原生模型不可用")?;
            rows.iter()
                .find(|row| row["isDefault"] == true)
                .or_else(|| rows.first())
                .and_then(|row| row["nativeModel"].as_str())
                .map(str::to_owned)
        };
        self.verify(service).await?;
        let commands = self.native.commands(model.as_deref()).await?;
        self.verify(service).await?;
        Ok(commands)
    }

    async fn idle(self: &Arc<Self>, service: &Gateway) -> bool {
        let binding = self.clone();
        let side = service
            .antigravity_controls
            .side(self.generation, &self.login, &self.session);
        service
            .antigravity
            .read(self.generation, move |store| {
                binding
                    .native
                    .verify_idle(&store.with_side_chat(side))
                    .map_err(|_| Failure::NativeUnavailable)
            })
            .await
            .is_ok()
            && self.current(service)
    }

    fn model_revision(&self, selection: &Option<AntigravityModel>) -> String {
        hex::encode(Sha256::digest(
            serde_json::to_vec(&(self.id, selection)).unwrap(),
        ))
    }
}

pub(super) async fn command_catalog(
    service: &Gateway,
    headers: &HeaderMap,
    generation: Uuid,
    session: &str,
) -> Response {
    let Some(owner) = service.auth.session_owner(headers) else {
        return disabled();
    };
    let Some(binding) = service
        .antigravity_controls
        .find(generation, &owner, session)
    else {
        return disabled();
    };
    let Ok(saved) = binding.selection(service).await else {
        return conflict();
    };
    let Ok(commands) = binding.commands(service, saved.as_ref()).await else {
        return unavailable(Failure::NativeUnavailable);
    };
    if !binding
        .selection(service)
        .await
        .is_ok_and(|selection| selection == saved)
        || !binding.current(service)
        || service.auth.session_owner(headers) != Some(owner)
    {
        return conflict();
    }
    Json(commands.project()).into_response()
}

pub(super) async fn apply_completion(
    service: &Gateway,
    generation: Uuid,
    login: &str,
    id: &str,
    page: &mut bridge_providers::antigravity::Page,
) {
    if service.local_management
        && service.auth.active_owner(login)
        && let Some(probe) = page.completion
        && let Some(binding) = service.antigravity_controls.find(generation, login, id)
        && let Ok(Some(end)) = tokio::time::timeout(
            Duration::from_secs(2),
            binding.last_completion(service, probe),
        )
        .await
        && binding.current(service)
        && service.auth.active_owner(login)
    {
        probe.apply(&mut page.messages, end);
    }
}

pub(in crate::api) async fn decorate(
    service: &Gateway,
    login: &str,
    generation: Uuid,
    session: &str,
    meta: &mut Value,
) {
    if !service.local_management || meta["archived"] != false {
        return;
    }
    let project = attachments::project(service, session.to_owned(), generation).await;
    if project.is_some() {
        meta["access"]["workspaceScope"] = json!("project");
    }
    let controls = &service.antigravity_controls;
    let Some(binding) = controls.find(generation, login, session) else {
        if let Ok(native) = discover(service, generation, login, session).await
            && native.controllable()
        {
            meta["connected"] = json!(true);
            meta["connectionState"] = json!("detached");
            meta["capabilities"]["resume"] = json!(true);
            meta["access"]["canReconnect"] = json!(true);
        }
        return;
    };
    let Ok(state) = binding.fresh(service).await else {
        controls.retire(&binding);
        return;
    };
    let Ok(selection) = binding.selection(service).await else {
        return;
    };
    let send = state.can_send
        && !controls.hooks.awaiting_tool(session).await
        && binding.idle(service).await;
    let follow_up = follow_up::decorate(service, &binding, &state, meta).await;
    if !binding.current(service) {
        return;
    }
    meta["modelCatalogIdentity"] = json!(binding.account);
    meta["draftAccountIdentity"] = json!(binding.account);
    meta["capabilities"]["models"] = json!(true);
    meta["capabilities"]["manualModels"] = json!(false);
    meta["capabilities"]["manualEffort"] = json!(false);
    meta["access"]["canConfigure"] = json!(true);
    if state.side_chats.is_some() && binding.project.is_some() && project == binding.project {
        meta["capabilities"]["sideChat"] = json!(true);
        meta["sideChatTarget"] = json!(state.side_chat_target(&binding.model_revision(&selection)));
    }
    if let Some(selection) = &selection {
        meta["model"] = json!(selection.model);
        meta["effort"] = json!(selection.effort);
    }
    meta["capabilities"]["send"] = json!(send || follow_up);
    meta["capabilities"]["attachments"] = json!(send);
    meta["capabilities"]["uploadFiles"] = json!(send);
    meta["capabilities"]["projectReferences"] =
        json!(send && project.is_some() && project == binding.project);
    meta["capabilities"]["queue"] = json!(follow_up);
    meta["capabilities"]["steer"] = json!(follow_up);
    meta["capabilities"]["sendModes"] = json!({"send":send,"queue":follow_up,"steer":follow_up});
    for capability in [
        "skills",
        "multiSkills",
        "slashCommands",
        "compact",
        "goal",
        "plan",
    ] {
        meta["capabilities"][capability] = json!(send);
    }
    meta["access"]["canSend"] = json!(send || follow_up);
    if send || follow_up {
        meta["sendTarget"] = json!({"expectedTurnId":state.stop_id(binding.id),"modelRevision":binding.model_revision(&selection)});
    }
    meta["connected"] = json!(true);
    meta["runtimeKnown"] = json!(true);
    meta["connectionState"] = json!("ready");
    meta["controlScope"] = json!("session");
    meta["status"] = json!(if state.active { "active" } else { "idle" });
    if state.active || send {
        meta["stopTarget"] = json!({"expectedTurnId":state.stop_id(binding.id)});
    }
    let mut requests: Vec<_> = state
        .requests
        .into_iter()
        .map(|mut request| {
            request.card["id"] = json!(request.id(binding.id));
            request.card
        })
        .collect();
    requests.extend(follow_up::approval_cards(service, &binding, state.user_turn, meta).await);
    let approve = !requests.is_empty();
    meta["requests"] = Value::Array(requests);
    meta["capabilities"]["approve"] = json!(approve);
    meta["capabilities"]["stop"] = json!(state.active || send);
    meta["capabilities"]["interrupt"] = json!(state.active);
    meta["access"]["canApprove"] = json!(approve);
    meta["access"]["canInterrupt"] = json!(state.active);
    meta["readOnly"] = json!(false);
    meta["access"]["readOnly"] = meta["readOnly"].clone();
}

fn conflict() -> Response {
    error(StatusCode::CONFLICT, "原生会话或请求已变化，请刷新聊天")
}
fn unknown() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({"status":"unknown","error":"结果待核对，请在原客户端检查"})),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Resume {
    id: Uuid,
    session_id: String,
}

fn authorize(
    service: &Gateway,
    headers: &HeaderMap,
    query: Option<String>,
    id: Uuid,
    session: &str,
) -> Result<(Uuid, String), Response> {
    if !service.local_management {
        return Err(disabled());
    }
    if query.is_some_and(|q| !q.is_empty()) || id.is_nil() || !valid_id(session) {
        return Err(error(StatusCode::BAD_REQUEST, "Antigravity 请求无效"));
    }
    let owner = service.auth.session_owner(headers).ok_or_else(disabled)?;
    let entry = service.antigravity.current().ok_or_else(disabled)?;
    Ok((entry.generation, owner))
}

pub(in crate::api) async fn resume(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Resume>,
) -> Response {
    let (generation, login) =
        match authorize(&service, &headers, query, input.id, &input.session_id) {
            Ok(value) => value,
            Err(response) => return response,
        };
    let native = match discover(&service, generation, &login, &input.session_id).await {
        Ok(native) if native.controllable() => native,
        Ok(_) => return disabled(),
        Err(reason) => return unavailable(reason),
    };
    let Ok(account) = native.account_identity().await else {
        return conflict();
    };
    let binding = Binding {
        id: Uuid::new_v4(),
        generation,
        login,
        project: attachments::project(&service, input.session_id.clone(), generation).await,
        session: input.session_id,
        account,
        native,
        sides: Default::default(),
        completion: Default::default(),
        created: Instant::now(),
    };
    let same = || async {
        discover(&service, generation, &binding.login, &binding.session)
            .await
            .is_ok_and(|owner| owner == binding.native)
    };
    if !same().await || binding.native.observe().await.is_err() || !same().await {
        return conflict();
    }
    let _guard = service.antigravity_controls.dispatch.read().await;
    if !service.antigravity.active(generation)
        || service.auth.session_owner(&headers).as_ref() != Some(&binding.login)
    {
        return disabled();
    }
    service.antigravity_controls.bind_hook(binding).await;
    Json(json!({"status":"ready"})).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Reply {
    id: Uuid,
    session_id: String,
    request_id: String,
    decision: String,
    #[serde(default)]
    answers: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Stop {
    id: Uuid,
    session_id: String,
    expected_turn_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Settings {
    id: Uuid,
    session_id: String,
    model_catalog_identity: String,
    model: String,
    #[serde(default)]
    effort: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Message {
    id: Uuid,
    session_id: String,
    expected_turn_id: String,
    model_revision: String,
    text: String,
    mode: String,
    #[serde(default)]
    plugins: Vec<String>,
    #[serde(default)]
    work_mode: WorkMode,
    #[serde(default)]
    attachments: Vec<String>,
    #[serde(default)]
    references: Vec<bridge_providers::workspace::ReferenceInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Compact {
    id: Uuid,
    session_id: String,
    expected_turn_id: String,
    model_revision: String,
}

pub(in crate::api) async fn compact(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Compact>,
) -> Response {
    let message = Message {
        id: input.id,
        session_id: input.session_id,
        expected_turn_id: input.expected_turn_id,
        model_revision: input.model_revision,
        mode: "send".into(),
        text: "/compact".into(),
        plugins: vec![],
        attachments: vec![],
        references: vec![],
        work_mode: WorkMode::Default,
    };
    execute(&service, headers, query, Action::Send(message)).await
}

enum Action {
    Reply(Reply),
    Stop(Stop),
    Send(Message),
    Settings(Settings),
}

pub(in crate::api) async fn settings(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Settings>,
) -> Response {
    execute(&service, headers, query, Action::Settings(input)).await
}

pub(in crate::api) async fn send(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Message>,
) -> Response {
    let file_count = input.attachments.len() + input.references.len();
    if file_count > crate::uploads::MAX_FILES {
        return error(StatusCode::BAD_REQUEST, "每条消息最多添加 10 个不同附件");
    }
    if file_count > 0 && input.mode != "send" {
        return error(StatusCode::BAD_REQUEST, "请等待当前回复结束后直接发送附件");
    }
    if !matches!(input.mode.as_str(), "send" | "queue" | "steer")
        || input.plugins.len() > 8
        || input
            .plugins
            .iter()
            .any(|name| name.is_empty() || name.len() > 256)
        || (input.work_mode == WorkMode::Goal
            && (file_count > 0 || !input.plugins.is_empty() || input.text.chars().count() > 4000))
        || (input.text.trim().is_empty() && file_count == 0)
        || input.text.contains(char::from(0))
        || input.text.chars().count() > 100_000
    {
        return error(StatusCode::BAD_REQUEST, "消息或发送方式无效");
    }
    if input.mode != "send" {
        return follow_up::enqueue(&service, headers, query, input).await;
    }
    let _permit = if input.attachments.is_empty() {
        None
    } else {
        let Ok(permit) = service.download_slots.try_acquire() else {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                "同时处理的附件过多，请稍后重试",
            );
        };
        Some(permit)
    };
    execute(&service, headers, query, Action::Send(input)).await
}

pub(in crate::api) async fn respond(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Reply>,
) -> Response {
    execute(&service, headers, query, Action::Reply(input)).await
}

pub(in crate::api) async fn stop(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Stop>,
) -> Response {
    execute(&service, headers, query, Action::Stop(input)).await
}

async fn save_settings(
    service: &Gateway,
    binding: &Binding,
    input: &Settings,
    write: writes::Guard<'_>,
    authorized: impl Fn() -> bool,
) -> Response {
    if input.model_catalog_identity != binding.account || binding.verify(service).await.is_err() {
        return conflict();
    }
    let Ok(model) = binding
        .native
        .resolve_model(&binding.account, &input.model, &input.effort)
        .await
    else {
        return error(StatusCode::CONFLICT, "请重新核对当前账号、模型与思考强度");
    };
    let _guard = service.antigravity_controls.dispatch.read().await;
    if binding.verify(service).await.is_err() || !authorized() || !write.dispatch() {
        return conflict();
    }
    let journal = service.receipts.clone();
    let id = input.id;
    let session = binding.session.clone();
    let account = binding.account.clone();
    match tokio::task::spawn_blocking(move || {
        journal.save_antigravity_model(id, &account, &session, &model)
    })
    .await
    {
        Ok(Ok(())) if authorized() => {
            Json(json!({"status":"accepted","id":id,"model":input.model,"effort":input.effort}))
                .into_response()
        }
        Ok(Err(_)) => conflict(),
        _ => unknown(),
    }
}

async fn prepare_send(
    service: &Gateway,
    binding: &Arc<Binding>,
    state: &Observation,
    input: &Message,
) -> Result<PreparedMessage> {
    ensure!(
        state.can_send
            && state.stop_id(binding.id) == input.expected_turn_id
            && binding.idle(service).await
    );
    let saved = binding.selection(service).await?;
    ensure!(binding.model_revision(&saved) == input.model_revision);
    let commands = if needs_commands(&input.text, &input.plugins, input.work_mode) {
        Some(binding.commands(service, saved.as_ref()).await?)
    } else {
        if let Some(selected) = &saved {
            binding.verify(service).await?;
            let live = binding
                .native
                .resolve_model(&binding.account, &selected.model, &selected.effort)
                .await?;
            ensure!(&live == selected, "原生模型已变化");
        }
        None
    };
    binding.native.prepare_message(
        &input.text,
        &input.plugins,
        input.work_mode,
        saved,
        commands.as_ref(),
        attachments::resolve(service, binding, input, true).await?,
    )
}

enum Dispatch<'a> {
    Reply(&'a bridge_providers::antigravity::Interaction, &'a Reply),
    Stop,
    Send(&'a Message, PreparedMessage),
}

async fn execute(
    service: &Gateway,
    headers: HeaderMap,
    query: Option<String>,
    action: Action,
) -> Response {
    let (id, session) = match &action {
        Action::Reply(reply) => (reply.id, &reply.session_id),
        Action::Stop(stop) => (stop.id, &stop.session_id),
        Action::Settings(input) => (input.id, &input.session_id),
        Action::Send(input) => (input.id, &input.session_id),
    };
    let (generation, owner) = match authorize(service, &headers, query, id, session) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let controls = &service.antigravity_controls;
    let Some(binding) = controls.find(generation, &owner, session) else {
        return disabled();
    };
    let authorized = || {
        service.auth.session_owner(&headers).as_ref() == Some(&owner) && binding.current(service)
    };
    let accepted = || Json(json!({"status":"accepted","id":id})).into_response();
    let write = match &action {
        Action::Stop(_) => None,
        _ => {
            let send = if let Action::Send(input) = &action {
                Some((binding.id, input.expected_turn_id.clone()))
            } else {
                None
            };
            let Some(guard) = controls.writes.begin(session, send) else {
                return conflict();
            };
            if let Action::Settings(input) = &action {
                return save_settings(service, &binding, input, guard, authorized).await;
            }
            Some(guard)
        }
    };
    let Ok(state) = binding.fresh(service).await else {
        controls.retire(&binding);
        return conflict();
    };
    if !authorized() {
        return disabled();
    }
    let (target, intent, dispatch) = match &action {
        Action::Reply(input) => {
            if let Some(ticket) = input.request_id.strip_prefix("agy-perm-") {
                let Ok(ticket) = Uuid::parse_str(ticket) else {
                    return conflict();
                };
                let _guard = controls.dispatch.read().await;
                return follow_up::answer(service, &binding, &state, ticket, input, write.unwrap())
                    .await;
            }
            let Some(request) = state
                .requests
                .iter()
                .find(|request| request.id(binding.id) == input.request_id)
            else {
                return conflict();
            };
            if request.validate(&input.decision, &input.answers).is_err() {
                return error(StatusCode::BAD_REQUEST, "审批选项或回答无效");
            }
            (
                request.target(&binding.account),
                json!([session, input.request_id, input.decision, input.answers]),
                Dispatch::Reply(request, input),
            )
        }
        Action::Stop(input) => {
            if state.stop_id(binding.id) != input.expected_turn_id {
                return conflict();
            }
            (
                state.stop_target(&binding.account),
                json!([session, input.expected_turn_id]),
                Dispatch::Stop,
            )
        }
        Action::Send(input) => {
            let Ok(prepared) = prepare_send(service, &binding, &state, input).await else {
                return conflict();
            };
            let mut intent = json!([
                session,
                input.expected_turn_id,
                input.model_revision,
                input.text,
                input.plugins,
                input.work_mode
            ]);
            if let Some(digest) = prepared.files_digest() {
                intent
                    .as_array_mut()
                    .unwrap()
                    .push(json!(hex::encode(digest)));
            }
            (
                state.send_target(&binding.account),
                intent,
                Dispatch::Send(input, prepared),
            )
        }
        Action::Settings(_) => unreachable!(),
    };
    let _guard = controls.dispatch.read().await;
    if !authorized() {
        return disabled();
    }
    let write = if let Action::Stop(input) = &action {
        let Some(guard) =
            controls
                .writes
                .stop(session, binding.id, &input.expected_turn_id, state.active)
        else {
            return conflict();
        };
        if !state.active {
            return accepted();
        }
        guard
    } else {
        write.unwrap()
    };
    let intent: [u8; 32] = Sha256::digest(intent.to_string().as_bytes()).into();
    let journal = service.receipts.clone();
    match tokio::task::spawn_blocking(move || journal.reserve_native_step(id, target, intent)).await
    {
        Ok(Ok(None)) => {}
        Ok(Ok(Some(true))) => return accepted(),
        Ok(Ok(Some(false))) => return unknown(),
        _ => return conflict(),
    }
    let ready = match &dispatch {
        Dispatch::Send(input, prepared) => {
            binding.fresh(service).await.is_ok_and(|latest| {
                latest.can_send && latest.stop_id(binding.id) == input.expected_turn_id
            }) && binding
                .selection(service)
                .await
                .is_ok_and(|current| current.as_ref() == prepared.selection())
                && binding.idle(service).await
                && match prepared.files_digest() {
                    None => true,
                    Some(digest) => attachments::resolve(service, &binding, input, false)
                        .await
                        .and_then(|files| files.digest())
                        .is_ok_and(|latest| latest == Some(digest)),
                }
        }
        _ => binding.verify(service).await.is_ok(),
    };
    if !ready
        || !controls
            .hooks
            .dispatch(&binding, &write, &action, authorized)
            .await
    {
        let journal = service.receipts.clone();
        let _ = tokio::task::spawn_blocking(move || {
            journal.cancel_prepared_native_step(id, target, intent)
        })
        .await;
        return conflict();
    }
    let result = match dispatch {
        Dispatch::Reply(request, input) => {
            binding
                .native
                .answer(request, &input.decision, &input.answers)
                .await
        }
        Dispatch::Stop => stop_active(service, &binding, &state, authorized).await,
        Dispatch::Send(_, prepared) => binding.native.send_message(prepared).await,
    };
    if result.is_err() || binding.verify(service).await.is_err() || !authorized() {
        return unknown();
    }
    let journal = service.receipts.clone();
    if matches!(
        tokio::task::spawn_blocking(move || journal.finish_native_step(id, target, intent)).await,
        Ok(Ok(()))
    ) {
        accepted()
    } else {
        unknown()
    }
}

async fn stop_active(
    service: &Gateway,
    binding: &Binding,
    before: &Observation,
    authorized: impl Fn() -> bool,
) -> Result<()> {
    binding.native.cancel(false).await?;
    let after = binding.fresh(service).await?;
    ensure!(before.same_trajectory(&after) && authorized());
    if after.active {
        ensure!(before.stop_id(binding.id) == after.stop_id(binding.id));
        binding.native.cancel(true).await?;
        let final_state = binding.fresh(service).await?;
        ensure!(before.same_trajectory(&final_state) && !final_state.active);
    }
    Ok(())
}
